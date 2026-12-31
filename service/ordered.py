"""One foreground microphone and independently finishing dictations.

An engine owns exactly one live recording. Keep its protocol and peer identity
until completion, even if the next hotkey starts a different engine. Filters
may finish in any order. Only the first recording can run a terminal action.
"""
import asyncio
import contextlib
import os
import time
from dataclasses import dataclass, replace

from . import choices, spoken
from .controller import Controller
from .editing import Editors
from .history import Recovery
from .pipeline import Execution, deliver
from ..core.control import peer
from ..core.engines import RECOGNITION, SEGMENTED, STREAMING
from ..core.menu_window import current as controls_window
from ..core.process import run
from ..deliver.guarded import Destination, focus
from ..shape.filters import chain
from ..shape.luna.session import Result
from ..shape.luna.client import OpenAI


MAX_PENDING = 8
MAX_LOCAL = 2  # A local recognizer can occupy several GiB.
MENU_WAIT = 20


async def in_menu(runtime, window):
    """The menu is never a destination or a source of destinations."""
    if window and (menu := controls_window(runtime)):
        pid, main = menu
        if window == main:
            return True
        try:
            # A confirmation dialog can take focus on behalf of the menu.
            if (await run(["xdotool", "getwindowpid", window], "", timeout=1)).strip() == pid:
                return True
        except (OSError, RuntimeError):
            return None  # The window disappeared or has no reliable owner.
    return False


async def capture_target(runtime, earlier=""):
    window = await focus()
    controls = await in_menu(runtime, window)
    if controls is None:
        return ""
    return earlier if controls else window


class SentToStudio(Exception):
    """Studio explicitly claimed a stopped dictation. Skip all desktop input."""


class HeldForFocus(RuntimeError):
    """Only this specific cause is safe to store. External errors can include speech."""


@dataclass(frozen=True)
class WaitingResult:
    text: str
    raw: str
    saved: bool


async def ready_to_deliver(owner, target, turn, result):
    if target is None or (turn and owner.history_only):
        return
    if turn and owner.claimed:
        # An unusual engine can emit multiple final records for one take.
        # A claim consumes one record only. Never paste the remainder behind Studio.
        raise RuntimeError("Additional text from this recording is available for recovery.")
    began = time.monotonic()
    deadline = began + MENU_WAIT
    waiting = False
    can_claim = bool(turn and not owner.selected_pipeline.action)
    try:
        while target and not owner.abandoned:
            if turn and owner.history_only:
                return
            active = await focus()
            if active == target:
                return
            if (not waiting or active) and not await in_menu(owner.runtime, active):
                break
            if not waiting:
                if can_claim:
                    owner.waiting_result = result
                await owner.publish(pipeline="waiting for you to return to the original window")
                waiting = True
            if time.monotonic() >= deadline or (can_claim and owner.claimed):
                break
            interval = .12 if time.monotonic() - began < 1 else .25
            if not can_claim:
                await asyncio.sleep(interval)
                continue
            with contextlib.suppress(TimeoutError):
                async with asyncio.timeout(interval):
                    await owner.wake_delivery.wait()
            if owner.claimed:
                break
        raise HeldForFocus("Window changed or unavailable. Dictation held for manual recovery.")
    finally:
        # focus() and in_menu() can both yield. A claim that won while either
        # was pending must defeat every exit path, including a matching target.
        if can_claim:
            owner.waiting_result = None
            if owner.claimed:
                raise SentToStudio()


def local_model(name):
    return name.startswith(("local/", "segmented/local/"))


class HistoryOnly(Exception):
    """The user released a slow job's place in the paste order."""


async def deliver_recording(owner, phrase, *, started, turn=None, target=None):
    # Bind listener phrases at arrival, before any focus or queue wait.
    plan = phrase.plan or owner.selected_pipeline or owner.home.resolve()
    execution = owner.execution if turn else Execution(plan)
    if not turn and owner.execution:
        owner.execution = execution
        execution.locked = True
    execution.start_live()
    editor = owner.editor if turn and plan.luna and owner.editor and not owner.editor.done else None
    if plan.action:
        await owner._permit_action(phrase)
    history = owner.history
    service = owner.parent if turn else owner
    final_text = phrase.text
    ident = None
    history_problem = None
    submit_warning = None
    voice = owner.voice if turn else None

    async def save(method, *args):
        nonlocal history_problem
        try:
            return await asyncio.to_thread(method, *args)
        except (OSError, ValueError, KeyError, TypeError):
            history_problem = "Could not save dictation history"
            return None

    if not plan.action:
        ident = await save(history.start, started, owner.state["engine"], plan.preset, phrase.text, phrase.clip)

    async def update(status, text=None):
        return await save(history.update, ident, status, text, execution.result())

    async def before(text):
        nonlocal final_text
        final_text = text
        saved = bool(ident and await update("Waiting", text))
        if turn and not turn.is_set():
            await owner.publish(pipeline="waiting for earlier dictation")
            await turn.wait()
        await ready_to_deliver(owner, target, turn, WaitingResult(text, phrase.text, saved))
        if owner.abandoned:
            raise RuntimeError("Delivery cancelled at shutdown")
        if turn:
            if owner.history_only:
                if not ident or history_problem:
                    raise RuntimeError("Could not keep this dictation in history")
                raise HistoryOnly()
            owner.committed = True  # Do not accept a hold after this point.

    async def send(method, text):
        nonlocal submit_warning
        destination = owner.parent.destination if turn else owner.destination
        if voice:
            if not text.strip():
                raise RuntimeError("Empty post-processor result. Nothing was sent.")
            requested = bool(voice.finished and voice.finished.action == "submit")
            submit = (voice.submit and not execution.raw_fallback and not (edited and edited.warning)
                      and not service.shutdown_deadline and not owner.cut_off
                      and not execution.remaining)  # Enter only after the last paste.
            review = (voice.review_id and voice.finished and voice.finished.action == "paste"
                      and not voice.manual and not voice.problem and not execution.raw_fallback
                      and not (edited and edited.warning) and not service.shutdown_deadline
                      and not owner.cut_off and service.recording == owner.recording
                      and not execution.remaining)
            confirmed = await destination.send_voice(method, text, target, voice.pin, submit=submit,
                                                     **({"review": True} if review else {}))
            if review and confirmed:
                if (owner.recording == service.recording and not service.starting_recording
                        and not service.shutdown_deadline and not service.abandoned):
                    service.arm_review(voice.review_id, destination.owner)
                else:
                    destination.owner.stdin.close()
            elif review:
                submit_warning = "Paste received. The window changed before spoken confirmation was available."
            if requested and not execution.remaining and not (submit and confirmed):
                submit_warning = "Pasted without pressing Enter. Check the destination."
        else:
            await destination.send(method, text, target)
        if editor and editor.plan == execution.plan and target == editor.target and remembered == text:
            # Never feed text added by a later script back to the model.
            owner.parent.editors.remember(editor, text)

    try:
        edited = remembered = None
        began = time.monotonic()
        if editor and editor.preview:
            # A preview never changes delivery. Transfer the editor out
            # of this take so its view can finish independently of paste.
            owner.editor = None
            if not editor.hidden_preview() and not editor.invalid:
                remembered = phrase.text
            owner.parent.monitor(owner.parent.finish_preview(editor, phrase.text, target))
            # Preview is detached. Handing it off says nothing about the
            # eventual model result and must not be reported as a successful edit.
            execution.record(plan.luna, began, 'preview started')
            edited = Result(phrase.text)
        elif editor:
            await owner.publish(pipeline="finishing Luna edits")
            edited = await editor.finish(phrase.text, target)
            remembered = editor.remembered
        if edited is not None and not editor.preview:
            execution.record(plan.luna, began, 'failed' if edited.warning else 'ok')
        warning = await deliver(plan, phrase.text, owner.publish, before_delivery=before, send=send,
                                edited=edited, execution=execution,
                                supervise=service.supervise_post if turn else None)
    except SentToStudio:
        if ident:
            await update("Sent to Studio", final_text)
        return history_problem or ('A filter failed. Studio received the original words.' if execution.raw_fallback else None)
    except HistoryOnly:
        if not await update("Kept in history"):
            raise RuntimeError(history_problem or "Held dictation cleared or expired before it finished")
        return None
    except BaseException as cause:
        if ident:
            result = execution.result()
            if isinstance(cause, HeldForFocus):
                result["delivery_issue"] = "focus"
            await save(history.update, ident, "Not delivered", final_text, result)
        if not plan.action and not ident and not owner._withheld(phrase):
            service.recovery.add(started, owner.state["engine"], execution.plan.preset, phrase.text, final_text)
        raise
    if execution.retained is not None:
        if ident:
            await update(*execution.retained)
        elif not owner._withheld(phrase) and execution.retained[0] == "Processing failed":
            service.recovery.add(started, owner.state["engine"], execution.plan.preset, phrase.text, phrase.text)
        return history_problem or warning
    if ident:
        await update("Pasted without Enter" if submit_warning else "Delivered")
    return "; ".join(filter(None, (warning, submit_warning, history_problem))) or None


class Take(Controller):
    """A separate command reader, speech reader and pipeline for one recording."""

    def __init__(self, parent):
        super().__init__(parent.config, parent.runtime, parent.state_path, parent.home.root)
        self.parent = parent
        self.state["engine"] = parent.state["engine"]
        self.worker = asyncio.create_task(self.output())
        self.turn = asyncio.Event()
        self.settled = asyncio.Event()
        self.history_only = self.committed = False
        self.editor = self.waiting_result = None
        self.claimed = False
        self.wake_delivery = asyncio.Event()
        self.voice = None

    def start_options(self, ident):
        route = RECOGNITION.get(self.state["engine"])
        streaming = bool(route and route.mode == STREAMING)
        if self.voice and self.selected_pipeline.action:
            raise ValueError("Choose a text post-processor for hands-free dictation.")
        preview = (self.home.root / "show-words").exists()
        self.editor = self.parent.editors.begin(ident, self.selected_pipeline, self.target,
                                                preview, streaming=streaming)
        if route and route.words_during_capture:
            self.execution.start_live()
            if self.voice:
                self.voice.begin(ident, self.generation, self.received_segments)
                if self.editor:
                    self.editor.project = spoken.project
                return {"draft": True, "voice": True, "require_quiet": True,
                        "preview": preview and not self.editor,
                        "hint": "Over to paste · Submit over to send" if self.voice.allow_submit else "Over to paste"}
            if self.editor:
                return {"draft": True}
        return {}

    def draft_update(self, packet):
        if not self.abandoned and self.voice:
            issue = self.voice.problem
            due = self.voice.receive(packet, self.generation)
            if self.voice.problem and not issue:
                self.parent.monitor(self.publish(error=self.voice.problem))
            elif (packet.get("id") == self.voice.ident and isinstance(packet.get("segment"), dict)
                  and packet["segment"].get("state") in ("text", "corrected")):
                self.voice.anticipate(self.parent.monitor)
            if due:
                if candidate := self.voice.schedule():
                    self.parent.monitor(self.voice_stop(self.voice, candidate))
        if not self.abandoned and self.editor:
            try:
                self.editor.update(packet)
            except Exception:
                # A malformed preview must not close the final speech socket.
                self.editor.invalid = True

    async def voice_stop(self, voice, candidate):
        # Never block the speech reader while scoring, taking a lock or
        # closing the microphone. A later onset invalidates this revision.
        if not await voice.approved(candidate):
            return
        parent = self.parent
        async with parent.lock:
            if (self.voice is not voice or self.generation != voice.generation
                    or parent.foreground() is not self or not self.capture_active
                    or self.stop_ack_task or self._cleanup_active or self.retirement_lock.locked()
                    or parent.shutdown_deadline or parent.abandoned or not voice.seal(candidate)):
                return
            try:
                await self.stop()
            except (OSError, RuntimeError, TimeoutError):
                await self.publish(error="Could not finish by voice. Check the recording.")

    async def accept(self, text, session=None, *, clip=None):
        if self.voice:
            text = self.voice.final(text)
            if not text.strip():
                return  # Never send an empty command or an empty Enter.
        await super().accept(text, session, clip=clip)

    async def keep_voice(self, phrase, reason):
        """A withdrawn or uncertain take stays recoverable without running any code."""
        plan = self.selected_pipeline
        try:
            ident = await asyncio.to_thread(self.history.start, self.started, self.state["engine"],
                                            plan.preset, phrase.text, phrase.clip)
            if ident:
                await asyncio.to_thread(self.history.update, ident, reason)
                return reason + ". Saved in history."
        except (ValueError, TypeError, KeyError, OSError):
            pass
        self.parent.recovery.add(self.started, self.state["engine"], plan.preset, phrase.text, phrase.text)
        return reason + ". Available in unsent results."

    async def close_editor(self):
        if self.editor:
            await self.editor.close()
            self.editor = None

    def holdable(self):
        return (self.history.enabled() and not self.capture_active and not self.history_only and not self.committed
                and self.state["state"] in ("transcribing", "delivering")
                and not self.selected_pipeline.action)

    async def publish(self, **changes):
        self.state.update(changes)
        if changes.get("state") in ("idle", "error") and not self.capture_active:
            self.settled.set()
        if self in self.parent.pending_takes:
            if "usage" in changes:
                self.parent.state["usage"] = changes["usage"]
            await self.parent.refresh()

    async def _deliver(self, phrase):
        if phrase.stray or self not in self.parent.pending_takes:
            raise RuntimeError("Speech outside a recording was withheld")
        if self.engine_completion is None:
            self.engine_completion = asyncio.get_running_loop().create_future()
        try:
            result = await self._validate_completion(self.engine_completion)
        except Exception:
            # A valid speech record may be followed by a failing completion.
            # It has not yet reached the normal delivery or history path.
            if not self.history.enabled() and not self._withheld(phrase) and not self.selected_pipeline.action:
                self.parent.recovery.add(self.started, self.state["engine"], self.selected_pipeline.preset,
                                         phrase.text, phrase.text, incomplete=True)
            raise
        if self.voice:
            if (not self.clean_stop or self.cut_off or self.recover_error or self.speech_error
                    or self.voice.problem or self.generation != self.voice.generation
                    or self.received_segments != result["emitted_segments"]
                    or self.received_segments != self.voice.emitted_before + 1
                    or self.selected_pipeline.action or phrase.recording != self.recording
                    or not (self.voice.manual or self.voice.finished)):
                return await self.keep_voice(phrase, "Voice stop unconfirmed")
            if self.voice.finished and self.voice.finished.action == "cancel":
                return await self.keep_voice(phrase, "Cancelled by voice")
        return await deliver_recording(self, phrase, started=self.started, turn=self.turn, target=self.target)

    async def close(self, *, graceful=False):
        await self.close_editor()
        if graceful and self.proc:
            # A provider may still be deleting uploaded audio on this engine.
            with contextlib.suppress(Exception):
                async with asyncio.timeout(30):
                    await self.command("shutdown", "stopped")
                    # A Segmented engine replies before its cleanup thread
                    # has finished deleting the provider's temporary jobs.
                    if self.proc:
                        await self.proc.wait()
        self._abandon()
        await self.kill()
        self.worker.cancel()
        for task in tuple(self.tasks):
            task.cancel()
        await asyncio.gather(self.worker, *self.tasks, return_exceptions=True)
        while not self.queue.empty():
            self.undelivered.append(self.queue.get_nowait().text)
        if self.undelivered:
            with contextlib.suppress(OSError):
                self.keep_transcript("\n".join(self.undelivered))


class OrderedController(Controller):
    def __init__(self, *args):
        super().__init__(*args)
        self.pending_takes = []
        self.engines = set()
        self.monitors = set()
        self.standby = None
        self.priming = False
        self.selection = 0
        # A process listener can hold the lifecycle lock all through its final
        # recognition. Apply excludes starts and other choices, never a stop.
        self.choice_lock = asyncio.Lock()
        self.problem = None
        self.failure = None
        self.recovery = Recovery()
        self.state["unsent"] = []
        self.state["history_enabled"] = self.history.enabled()
        self.state["queue"] = []
        self.state["recording_plan"] = None
        self.destination = Destination()
        self.editors = Editors()
        self.voice_judge = OpenAI()
        self.voice_starts = {}
        self.review = None
        self.starting_recording = False
        self.script_lock = None

    async def publish(self, **changes):
        if (self.script_lock and not self.starting_recording and not self.pending_takes
                and changes.get("state") in ("idle", "error")
                and not self.capture_active and not self.delivering and self.queue.empty()):
            self.release_scripts()
        if not self.pending_takes:
            phase = changes.get("state", self.state["state"])
            changes["recording_plan"] = (self.row(self) if self.execution and phase not in ("idle", "error")
                                         else None)
        changes["unsent"] = self.recovery.descriptions()
        changes["history_enabled"] = self.history.enabled()
        changes["pending_submit"] = self.review[0] if self.review and not self.pending_takes else None
        await super().publish(**changes)

    def drop_review(self):
        review, self.review = self.review, None
        if review:
            review[1].stdin.close()
            self.state["pending_submit"] = None

    def arm_review(self, ident, helper):
        """A confirmed voice paste leaves one private pipe to that same X11 guard."""
        self.drop_review()
        async def watch():
            try:
                async with asyncio.timeout(300):
                    return await helper.stdout.readline() == b"submitted\n"
            except (OSError, TimeoutError, ValueError):
                return False
            finally:
                if self.review and self.review[1] is helper:
                    self.drop_review()
                    await self.publish()
        self.review = (ident, helper, self.monitor(watch()), time.monotonic() + 300)

    async def finish_review(self, request):
        async with self.lock:
            if not self.review or request.get("id") != self.review[0]:
                return dict(submitted=False)
            _, helper, result, deadline = self.review
            # Consume the permission before any await, including the failure path.
            self.review = None
            self.state["pending_submit"] = None
            try:
                if (request.get("submit") is not True or time.monotonic() >= deadline
                        or self.shutdown_deadline or self.abandoned or self.pending_takes
                        or self.capture_active or self.starting_recording or helper.returncode is not None
                        or helper is not self.destination.owner or result.done()):
                    return dict(submitted=False)
                async with asyncio.timeout(1.5):
                    helper.stdin.write(b"S")
                    await helper.stdin.drain()
                    return dict(submitted=await asyncio.shield(result))
            except (OSError, TimeoutError, RuntimeError):
                # An uncertain result must never be retried.
                return dict(submitted=False)
            finally:
                helper.stdin.close()
                await self.publish()

    @staticmethod
    def row(take):
        progress = take.execution
        return dict(id=take.recording, started=take.started, engine=take.state["engine"],
                    luna_timing=choices.timing(take.state["engine"]),
                    state=take.state["state"], pipeline=take.state["pipeline"],
                    hands_free=bool(getattr(take, "voice", None)),
                    can_hold=isinstance(take, Take) and take.holdable(), history_only=getattr(take, 'history_only', False),
                    started_preset=progress.original.preset if progress else None,
                    next_phrase=choices.describe(take.selected_pipeline) if progress and take.listener
                                and take.listener.segments is None else None,
                    begun=progress.begun if progress else 0, delivering=bool(progress and progress.delivering),
                    can_insert=getattr(take, 'waiting_result', None) is not None and not take.history_only,
                    **(choices.describe(progress.plan) if progress else {}))

    def release_scripts(self):
        if self.script_lock:
            self.script_lock.close()
            self.script_lock = None

    def persist(self, name):
        super().persist(name)
        if not self.pending_takes:
            self.failure = self.problem = None
        if (name == self.state["engine"] and local_model(name)
                and name not in self.config["engines"]):
            # The built-in file worker reads capture options on each start.
            return
        self.selection += 1
        if self.standby:
            old, self.standby = self.standby, None
            self.monitor(self.retire(old, graceful=True))

    def monitor(self, coroutine):
        monitor = asyncio.create_task(coroutine)
        self.monitors.add(monitor)
        monitor.add_done_callback(self.monitors.discard)
        return monitor

    def supervise_post(self, task):
        """Draining waits for observers. Forced shutdown cancels their process groups."""
        def completed(worker):
            self.monitors.discard(worker)
            if not worker.cancelled() and worker.exception() and not self.abandoned:
                self.problem = self.problem or "Background post-processor work failed"
                self.monitor(self.refresh())

        self.monitors.add(task)
        task.add_done_callback(completed)

    async def finish_preview(self, editor, text, target):
        try:
            result = await editor.finish(text, target)
            warning = result.warning
        except Exception:
            warning = "Luna preview unavailable"
        finally:
            await editor.close()
        if warning and self.editors.foreground is editor and not editor.superseded and not self.abandoned:
            self.problem = self.problem or warning
            await self.refresh()

    async def prime(self, selection):
        """Prepare at most one idle cloud process. Never start a recording."""
        take = None
        try:
            if selection != self.selection or self.shutdown_deadline is not None:
                return
            take = Take(self)
            self.engines.add(take)
            async with asyncio.timeout(4):
                await take.spawn()
            if (selection == self.selection and self.standby is None
                    and not self.abandoned and self.shutdown_deadline is None):
                self.standby = take
                take = None
        except (OSError, RuntimeError, ValueError, TimeoutError):
            pass  # A failed optimization must not interrupt a real take.
        finally:
            self.priming = False
            if take:
                await self.retire(take)

    async def speech(self, reader, writer):
        # The speech socket stays stable for configured engine wrappers.
        # A child can connect before create_subprocess_exec returns its PID.
        pid, uid = peer(writer.get_extra_info("socket"))
        if uid == os.getuid():
            for _ in range(100):
                if self.proc and self.proc.pid == pid:
                    return await super().speech(reader, writer)
                for take in tuple(self.engines):
                    if take.proc and take.proc.pid == pid:
                        return await take.speech(reader, writer)
                await asyncio.sleep(.01)
        writer.close()
        with contextlib.suppress(ConnectionError):
            await writer.wait_closed()

    async def refresh(self):
        takes = self.pending_takes
        self.capture_active = any(t.capture_active or t.state["state"] == "starting" for t in takes)
        current = takes[-1] if takes else None
        phase = "error" if self.failure else "idle"
        if current:
            phase = current.state["state"]
            if phase in ("idle", "error") and not self.capture_active:
                phase = "delivering"
        select = bool(takes and phase in ("transcribing", "delivering")
                      and not self.capture_active and not self.shutdown_deadline)
        start = select and self.spec()["protocol"] == "jsonl" and not self.queue_limit()
        await self.publish(state=phase, queue_start=start, queue_select=select,
                           connected=bool(current and current.connected.is_set()),
                           pipeline=current.state["pipeline"] if current else "idle",
                           error=(current and current.state["error"]) or self.problem,
                           recording_plan=self.row(current) if current else None,
                           queue=[self.row(t) for t in takes])

    def advance(self):
        for take in self.pending_takes:
            take.turn.set()
            if not take.history_only:
                break

    async def selected(self, name):
        if not self.pending_takes:
            return await super().selected(name)
        # Subscribers must never see idle with the previous engine's permissions.
        self.state["engine"] = name
        await self.refresh()

    def foreground(self):
        if self.pending_takes:
            take = self.pending_takes[-1]
            if (take.execution and take.recording == self.recording and not take.settled.is_set()
                    and not take.history_only and not take.abandoned):
                return take
        elif self.execution and self.state["recording_plan"]:
            return self

    async def apply_pipeline(self, request):
        # Serialize requests against starts. The event loop still services audio
        # and advances filters while the filesystem part waits on an editor.
        async with self.choice_lock:
            if self.shutdown_deadline is not None or self.abandoned:
                raise RuntimeError("Controller is shutting down")

            def cancelled():
                return self.shutdown_deadline is not None or self.abandoned or self.shutdown.is_set()

            saved = await asyncio.to_thread(choices.apply, self.home, request, cancelled=cancelled)
            plan = saved
            # From here through the swap we do not yield. Every phase sets its
            # cursor before the first await, including delivery and live edits.
            owner = self.foreground()
            expected = request.get("current")
            changed = False
            if owner and expected and request.get("keep_delivery"):
                original = owner.selected_pipeline
                plan = replace(plan, input_method=original.input_method, method=original.method)
                changed = (plan.delivery_identity != original.delivery_identity
                           or plan.identities != saved.identities)
            by_phrase = (owner is self and self.listener is not None and self.listener.segments is None
                         and not self.listener.stopping and self.capture_active)
            if not expected:
                reason = "For the next recording."
            elif not owner or expected != dict(id=owner.recording, started=owner.started):
                reason = "That recording is no longer in front."
            elif changed:
                reason = "A delivery program or pipeline file changed after selection."
            elif owner is self and owner.selected_pipeline.luna != plan.luna:
                reason = "This listener cannot change Luna while recording."
            elif by_phrase and owner.selected_pipeline.action == plan.action:
                reason = ""
            elif (owner is not self and owner.execution.live_started and owner.selected_pipeline != plan
                  and owner.editor and owner.editor.session and owner.editor.session.context):
                reason = "Luna already started with the previous pipeline's context."
            else:
                reason = owner.execution.reason(plan)
            switched = not reason
            if switched:
                progress = owner.execution
                reason = (f"Switch from step {progress.begun + 1}." if progress.begun
                          else "This recording can still switch.")
                if by_phrase:
                    reason = "From the next phrase. Already received phrases keep their pipeline."
                if request.get("preview") is not True:
                    if (owner is not self and owner.selected_pipeline != plan and not progress.live_started
                            and (owner.editor or plan.luna)):
                        # File engines only begin Luna with the final transcript.
                        old = owner.editor
                        try:
                            owner.editor = self.editors.begin(owner.recording, plan, owner.target,
                                                               (self.home.root / "show-words").exists())
                        except Exception:
                            return dict(applied="next", reason="Could not prepare Luna for this recording.",
                                        recording_plan=self.state["recording_plan"],
                                        next_pipeline=choices.describe(saved))
                        if old:
                            self.monitor(old.close())
                    owner.selected_pipeline = plan
                    if not by_phrase or not progress.locked:
                        progress.plan = plan
                    if owner is self:
                        await self.publish()
                    else:
                        await self.refresh()
            return dict(applied="current" if switched else "next", reason=reason,
                        recording_plan=self.state["recording_plan"], next_pipeline=choices.describe(saved))

    async def insert_here(self, request):
        if not await in_menu(self.runtime, await focus()):
            raise ValueError("Focus Studio to insert a waiting result")
        # Only the queue head which already reached its ordered turn is eligible.
        # No await between checking that it is still waiting and claiming it.
        for take in self.pending_takes:
            if (type(request.get("id")) is int and take.recording == request["id"]
                    and take.started == request.get("started")
                    and take.waiting_result is not None and not take.claimed and not take.committed
                    and not take.history_only and not take.abandoned):
                result, take.waiting_result = take.waiting_result, None
                take.claimed = take.committed = take.execution.delivering = True
                take.wake_delivery.set()
                reply = dict(text=result.text)
                if take.execution.raw_fallback:
                    reply["raw_fallback"] = True
                if not result.saved:
                    # The socket can close before the reply or the page can
                    # disappear before insertion. Acknowledge only after success.
                    reply["receipt"] = self.recovery.add(take.started, take.state["engine"],
                                                        take.execution.plan.preset, result.raw, result.text,
                                                        claimed=True)
                await self.refresh()
                return reply
        raise ValueError("That recording is no longer waiting here")

    def snapshot(self):
        return dict(self.state, history_enabled=self.history.enabled(), unsent=self.recovery.descriptions())

    async def dispatch(self, request):
        command = request.get("command")
        if command == "voice-review":
            return await self.finish_review(request)
        if command == "voice-judge":
            from .replies import assess
            return await assess(self.voice_judge, request)
        if command == "voice-start":
            return await self.voice_start(request)
        if command in ("set-history", "get-history"):
            if (request.get("root") != str(self.home.root.resolve()) or
                    request.get("state") != str(self.history.path.parent.resolve())):
                raise ValueError("The service and this menu use different history or settings folders")
            if command == "get-history":
                return dict(history_enabled=self.history.enabled())
            await asyncio.to_thread(self.history.set_enabled, self.home, request.get("enabled"))
            await self.publish()
            return dict(history_enabled=self.state["history_enabled"])
        if command in ("unsent-text", "discard-unsent"):
            reply = self.recovery.request(request)
            if command == "discard-unsent":
                await self.publish()
            return reply
        if command == "insert-here":
            return await self.insert_here(request)
        if command == "apply-pipeline":
            return await self.apply_pipeline(request)
        if request.get("command") != "hold":
            return await super().dispatch(request)
        async with self.lock:
            if self.shutdown_deadline is not None or self.abandoned:
                raise RuntimeError("Controller is shutting down")
            ident = request.get("id")
            for take in self.pending_takes:
                if type(ident) is int and take.recording == ident and take.holdable():
                    if request.get("started", take.started) != take.started:
                        break  # Stale menu from an earlier service instance.
                    take.history_only = True
                    take.wake_delivery.set()
                    self.advance()
                    await self.refresh()
                    return self.state.copy()
            raise ValueError("Choose a stopped dictation that has not started pasting")

    def toggle_stops(self):
        if self.pending_takes:
            return self.capture_active
        return super().toggle_stops()

    def _check_selection(self):
        if self.pending_takes and not self.capture_active:
            return
        super()._check_selection()

    async def spawn(self):
        # This parent spawns only process listeners. Controller.start has
        # accepted the start and checked that the previous session drained.
        self.process_target = await capture_target(self.runtime)
        self.destination.unconfirmed.clear()
        await super().spawn(target=self.process_target)

    def queue_limit(self):
        if len(self.pending_takes) >= MAX_PENDING:
            return "Dictation queue is full. Wait for an earlier recording to finish."
        if local_model(self.state["engine"]) and sum(
                local_model(t.state["engine"]) for t in self.pending_takes) >= MAX_LOCAL:
            return "Two on-device recognizers are already busy"

    async def voice_start(self, request):
        """Start, never toggle. A repeated wake receipt cannot stop or reopen a take."""
        from ..deliver.guarded import pin_voice_target
        key, window = request.get("id"), request.get("window")
        if (not isinstance(key, str) or not 1 <= len(key) <= 96 or type(window) is not int
                or not 0 < window < 2**32):
            raise ValueError("Hands-free dictation needs an identified window and wake event.")
        async with self.lock:
            if key in self.voice_starts:
                return self.voice_starts[key]
            if (self.capture_active or self.shutdown_deadline or self.abandoned or self.shutdown.is_set()
                    or self.listener or self.delivering or not self.queue.empty()):
                raise ValueError("The microphone is busy.")
            route = RECOGNITION.get(self.state["engine"])
            if not route or route.mode != SEGMENTED or self.spec()["protocol"] != "jsonl":
                raise ValueError("Choose Segmented recognition for hands-free dictation.")
            target = await capture_target(self.runtime)
            if target != str(window):
                raise ValueError("The original window is no longer focused.")
            pin = await pin_voice_target(target)
            voice = spoken.VoiceTake(pin, submit=request.get("submit") is True,
                                     review_id=key if request.get("review") is True else None,
                                     judge=self.voice_judge if request.get("judge") is True else None)
            await self._until_abandoned(self.start((target, voice)), "the recorder had not started")
            if not self.capture_active or not self.pending_takes or self.pending_takes[-1].voice is not voice:
                raise RuntimeError("Hands-free recording did not start.")
            reply = dict(recording=self.recording)
            if len(self.voice_starts) >= 64:
                del self.voice_starts[next(iter(self.voice_starts))]
            self.voice_starts[key] = reply
            return reply

    async def start(self, voice=None):
        if self.capture_active:
            return
        self.drop_review()
        async with self.choice_lock:
            # A previous take can drain while we wait for Apply or retire a
            # warm engine. Reserve after that wait and keep the reservation
            # through the handoff to the newly registered recording.
            self.starting_recording = True
            try:
                await self.reserve_scripts()
                return await self.start_recording(voice)
            finally:
                self.starting_recording = False
                if not self.pending_takes and not self.capture_active and not self.delivering and self.queue.empty():
                    self.release_scripts()

    async def reserve_scripts(self):
        # A queued plan holds executable paths. Block shared script replacement
        # until the last take finishes. Only the atomic rename can delay a start.
        if self.script_lock is None:
            self.home.root.mkdir(parents=True, exist_ok=True)
            with contextlib.ExitStack() as lock:
                for attempt in range(11):
                    try:
                        lock.enter_context(chain.scripts_in_use(self.home))
                        break
                    except BlockingIOError:
                        if attempt == 10:
                            raise RuntimeError("A script update is still in progress") from None
                        await asyncio.sleep(.005)
                self.script_lock = lock.pop_all()

    async def start_recording(self, voice=None):
        if self.spec()["protocol"] != "jsonl":
            if self.pending_takes:
                raise RuntimeError("Wait for queued dictation before starting the listener")
            self.editors.begin(None, None, None, False)
            return await super().start()
        name = self.state["engine"]
        local = local_model(name)
        if reason := self.queue_limit():
            raise RuntimeError(reason)
        # Foreground status belongs to this start, even while we look
        # up the destination or wait for the engine to accept a command.
        self.editors.dismiss_foreground()
        if not self.pending_takes:
            self.problem = self.failure = None
            self.destination.unconfirmed.clear()
        take, self.standby = self.standby, None
        if take and take.state["engine"] != name:
            await self.retire(take)
            take = None
        if not take:
            take = Take(self)
            self.engines.add(take)
        self.recording += 1
        take.recording = self.recording - 1  # Controller.start increments it.
        take.execution = None
        take.voice = voice[1] if voice else None
        take.started = time.time()
        take.history_only = take.committed = take.claimed = False
        take.waiting_result = None
        take.wake_delivery.clear()
        take.turn.clear()
        take.settled.clear()
        self.pending_takes.append(take)
        self.advance()
        try:
            take.target = await capture_target(self.runtime)
            if voice and take.target != voice[0]:
                raise ValueError("The destination changed during voice activation.")
            await take.start()
        except BaseException:
            self.pending_takes.remove(take)
            await self.retire(take)
            await self.refresh()
            raise
        self.monitor(self.finish_take(take, local))
        if take.can_standby and not local and not self.priming:
            self.priming = True
            self.monitor(self.prime(self.selection))

    async def stop(self):
        if self.pending_takes:
            take = self.pending_takes[-1]
            if take._cleanup_active or take.retirement_lock.locked():
                return  # The failed engine is already being stopped.
            if self.cut_off:
                take.cut_off = True
            if take.capture_active and take.voice:
                # Physical stop always wins over a speculative voice gesture.
                take.voice.manual = True
            elif take.capture_active and not self.cut_off:
                # You can move to the intended editor while dictating.
                target = await capture_target(self.runtime, take.target)
                if (take not in self.pending_takes or not take.capture_active
                        or take._cleanup_active or take.retirement_lock.locked()):
                    return  # Failure or natural stop while finding the window.
                take.target = target
                if take.editor:
                    take.editor.retarget(target)
            try:
                await take.stop()
            except Exception as exc:
                if self.shutdown_deadline is None:
                    raise
                # A failed final WAV must not abandon independent takes.
                self.stop_error = str(exc) or "Could not stop the foreground recording"
            return
        if (self.listener and self.listener.segments is not None and self.capture_active
                and not self.cut_off):
            self.listener.target = await capture_target(self.runtime, self.listener.target)
        await super().stop()

    async def accept(self, text, session=None, *, clip=None):
        plan = self.selected_pipeline
        if self.execution:
            self.execution.locked = True
        if session is not None and session.segments is None:
            # Classic can keep listening while the user moves between apps.
            # Bind each phrase when it arrives, before any slow text filters.
            if not self.delivering and self.queue.empty():
                self.destination.unconfirmed.clear()
            target = await capture_target(self.runtime)
        else:
            target = session.target if session is not None else self.process_target
        await super().accept(text, session, target=target, clip=clip, plan=plan)

    async def _deliver(self, phrase):
        try:
            return await deliver_recording(self, phrase, started=time.time(), target=phrase.target)
        finally:
            if self.listener and self.listener.segments is None and self.selected_pipeline:
                self.execution = Execution(self.selected_pipeline)

    async def retire(self, take, *, graceful=False):
        await take.close(graceful=graceful)
        self.engines.discard(take)

    async def finish_take(self, take, local):
        await take.settled.wait()
        for task in (take.completion_task, take.stop_ack_task, take.engine_cleanup):
            if task:
                await asyncio.shield(task)
        await take.queue.join()
        await take.close_editor()
        if take.state["error"]:
            self.problem = take.state["error"]
        if take.state["state"] == "error":
            self.failure = take.state["error"] or "Dictation failed"
        self.pending_takes.remove(take)
        self.advance()
        await self.refresh()
        # Keep a single expensive local ASR resident. Cloud cleanup must
        # never delay the next start, so it retires on its own engine.
        if (local and take.state["engine"] == self.state["engine"]
                and self.standby is None and take.state["state"] == "idle"
                and not self.abandoned and take.connected.is_set()):
            self.standby = take
        else:
            await self.retire(take, graceful=True)

    async def drain_recordings(self):
        self.drop_review()
        await super().drain_recordings()
        if self.monitors:
            await asyncio.wait(self.monitors)
        if self.standby:
            standby, self.standby = self.standby, None
            await self.retire(standby, graceful=True)
        if self.failure:
            raise RuntimeError(self.failure)

    def _abandon(self):
        super()._abandon()
        for take in self.engines:
            take._abandon()

    async def close_recordings(self):
        self.drop_review()
        await super().close_recordings()
        for task in tuple(self.monitors):
            task.cancel()
        await asyncio.gather(*self.monitors, return_exceptions=True)
        await asyncio.gather(*(take.close() for take in tuple(self.engines)))
        await self.editors.close()
        await self.voice_judge.close()
        self.release_scripts()
        await self.destination.close()
