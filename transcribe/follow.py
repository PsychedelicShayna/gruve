"""Follow a recorder's private PCM file while it grows, without opening another mic."""
import asyncio
import contextlib
import os
from pathlib import Path
import threading
import time

from ..core.settings import config_path
from .dictation.preview import window


def show_words():
    return Path(os.environ.get("GRUVE_ENGINE_SETTINGS") or config_path().parent) / "show-words"


class Follower:
    """One recording, with separate signals for final EOF and discard.

    Keep a descriptor across the recorder's rename/unlink. Only stop signals EOF.
    A read returning no bytes during recording just means we have caught up.
    """
    def __init__(self, path, work, *, overlay=None, updates=None, voice=False, quiet=False,
                 preview=False, hint=None):
        self.source = path.open("rb", buffering=0)
        self.work = work
        self.updates = updates
        self.overlay = show_words().exists() if overlay is None else overlay
        # A voice take also forwards what only its controller needs: measured
        # silence and a segment whose recognition failed. Never to the window.
        self.voice = updates if voice and updates is not None else None
        self.quiet = bool(quiet) and self.voice is not None
        self.preview = bool(preview) and self.voice is not None
        self.hint = hint if self.preview else None
        self.loop = asyncio.new_event_loop()
        self.stop = asyncio.Event()
        self.task = None
        self.done = threading.Event()
        self.aborted = threading.Event()
        self.error = self.text = None
        self.warnings = []
        # A normal engine exit after delivery must let remaining cleanup drain.
        self.thread = threading.Thread(target=self._run, name="dictation-follower", daemon=False)
        try:
            self.thread.start()
        except BaseException:
            self.source.close()
            self.loop.close()
            raise

    def warn(self, message):
        if message not in self.warnings and len(self.warnings) < 4:
            self.warnings.append(message)

    def ready(self, text):
        # Recognition may be finished while provider cleanup is still draining.
        if not self.done.is_set():
            self.text = text
            self.done.set()

    async def _record(self):
        self.task = asyncio.current_task()
        if self.aborted.is_set():
            raise asyncio.CancelledError
        if self.updates is not None and not self.preview:
            return await self.work(self, self.updates)
        with window() if self.overlay else contextlib.nullcontext() as preview:
            show = preview.update if preview else lambda event: None
            if self.updates is None:
                return await self.work(self, show)
            if preview and self.hint:
                preview.instruct(self.hint)

            def emit(event):
                # The controller first. The window may be slow or gone.
                self.updates(event)
                show(event)
            return await self.work(self, emit)

    def _run(self):
        try:
            with asyncio.Runner(loop_factory=lambda: self.loop) as runner:
                self.ready(runner.run(self._record()))
        except BaseException as exc:
            if not self.done.is_set():
                self.error = exc if isinstance(exc, Exception) else RuntimeError("Recording interrupted")
        finally:
            self.source.close()
            self.done.set()

    async def audio(self, block=4096):
        while True:
            # Check before the read, so a stop racing an empty read still drains the tail.
            ended = self.stop.is_set()
            data = self.source.read(block)
            if data:
                yield data
                await asyncio.sleep(0)
            elif ended:
                break
            else:
                await asyncio.sleep(0.025)

    async def feed(self, output, stop):
        try:
            async for data in self.audio(65536):
                output.write(data)
                await output.drain()
        finally:
            output.close()

    def cancel(self):
        self.aborted.set()
        with contextlib.suppress(RuntimeError):
            self.loop.call_soon_threadsafe(self._abort)

    def _abort(self):
        if self.task is not None and not self.task.done():
            self.task.cancel()

    def finish(self, timeout, paused=None):
        try:
            with contextlib.suppress(RuntimeError):
                self.loop.call_soon_threadsafe(self.stop.set)
            while timeout > 0:
                before = time.monotonic()
                if self.done.wait(min(timeout, 0.25) if paused else timeout):
                    break
                if not paused or not paused():
                    timeout -= time.monotonic() - before
            if not self.done.is_set():
                raise TimeoutError("Timed out waiting for final recognition")
        except BaseException:
            self.cancel()
            self.thread.join(4)
            raise
        if self.error:
            raise self.error
        return self.text


class FollowingProvider:
    TRIM_SILENCE = False
    session = None

    def quiet_evidence(self):
        """Whether a voice take of this provider reports measured silence."""
        return False

    def begin_capture(self, raw, *, updates=None, **voice):
        self.cancel_capture()
        self.session = Follower(raw, self.recognize, updates=updates, **voice)

    def cancel_capture(self):
        session, self.session = self.session, None
        if session:
            session.cancel()

    def finish(self, timeout, cleanup):
        session = self.session
        if not session:
            raise RuntimeError("No recording in progress")
        try:
            return session.finish(timeout, getattr(self, "pause_clock", None))
        finally:
            self.session = None
            if session.warnings:
                cleanup.model_warning = "; ".join(session.warnings)

    def close(self):
        self.cancel_capture()
