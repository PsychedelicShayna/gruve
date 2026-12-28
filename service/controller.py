"""Single lifecycle authority; destination-independent speech and control sockets."""
import asyncio
import contextlib
import fcntl
import json
import os
import signal
import sys
import time
import uuid
from dataclasses import dataclass
from .engine_specs import engine_spec
from .history import History
from .pipeline import Execution, Home, Pipeline, deliver
from ..core.control import peer
from ..core.engines import engine_names
from ..core.files import save
from ..core.paths import listener_home
from ..core.process import processor_time, recorders, refuse_in_test, remember, run
from ..hear.stuck import Watch
from ..hear.envelope import checked


# Long enough for xAI Capture.stop to SIGINT and finalize the WAV (it waits
# 5s), short enough that a wedged engine is killed and the microphone released.
ENGINE_ERROR_STOP_TIMEOUT = 10
# For a listener whose recorder can't be seen: it sends a cut-off phrase only as its last
# act and then closes the connection, about 0.1 s later.
LIVE_ACTION_WAIT = 1
# How long an engine may take to end, and a listener that is still transcribing.
END_LIMIT, FLUSH_LIMIT = 10, 30


def status_line(payload):
    """Keep large queues readable by the 64 KiB bar. Status still has full details."""
    line = (json.dumps(payload) + '\n').encode()
    if len(line) < 64 * 1024:
        return line
    state = payload.get('result', payload)
    if not isinstance(state, dict) or 'recording_plan' not in state:
        return line

    def summary(row):
        if not row:
            return row
        result = row.copy()
        result.pop('step_info', None)
        result['step_count'] = len(result.pop('steps', ()))
        result['details_omitted'] = True
        if result.get('next_phrase'):
            result['next_phrase'] = summary(result['next_phrase'])
        return result

    small = dict(state, recording_plan=summary(state['recording_plan']),
                 queue=[summary(row) for row in state.get('queue', ())])

    def encode(value):
        response = value if state is payload else dict(payload, result=value)
        return (json.dumps(response) + '\n').encode()

    line = encode(small)
    if len(line) < 64 * 1024:
        return line
    # An engine's usage report can itself exceed the reader's buffer.
    small.pop('usage', None)
    line = encode(small)
    if len(line) < 64 * 1024:
        return line
    essentials = {key: value[:384] if isinstance(value, str) else value
                  for key, value in state.items() if key in ('state', 'engine', 'pipeline', 'error',
                                                            'connected', 'queue_start', 'queue_select')
                  and (isinstance(value, (str, bool)) or value is None)}
    return encode(dict(essentials, details_omitted=True))


class SpeechMissing(RuntimeError):
    """An engine may still send speech of a recording that is over."""


class ListenerSession:
    def __init__(self, buffered, target=None):
        self.target = target
        self.segments = [] if buffered else None
        self.eof = asyncio.Event()
        self.settled = asyncio.Event()  # The outcome of a stop is known.
        self.stopping = False
        self.ready = asyncio.Event()
        self.error = None
        self.pid = None
        self.recorders = set()
        self.cut_off = False  # The microphone was gone before anyone asked to stop.
        self.lines = 0
        self.cancelled = False

    def recorder_lost(self):
        """The recorder ends before the listener flushes the phrase it was cutting off."""
        return bool(self.recorders) and not self.recorders & recorders(self.pid)


@dataclass(frozen=True)
class Phrase:
    text: str
    recording: int
    session: ListenerSession | None = None
    stray: bool = False  # Belongs to no recording.
    target: str | None = None
    clip: dict | None = None
    plan: Pipeline | None = None


class Controller:
    def __init__(self, config, runtime, state_path, home):
        self.config, self.runtime, self.state_path = config, runtime, state_path
        self.home = Home(home)
        self.history = History(state_path)
        saved = json.loads(state_path.read_text()) if state_path.exists() else {}
        self.state = dict(state='idle', pipeline='idle', engine=saved.get('engine', 'xai'),
                          connected=False, error=None, usage=None)
        self.proc = None
        self.listener = None
        self.session = None  # The last listener session, also once self.listener is gone.
        self.pending = {}
        self.subscribers = set()
        self.queue = asyncio.Queue()  # Unbounded: a waiting phrase must be in it to be saved at exit.
        self.delivering = False
        self.lock = asyncio.Lock()
        self.retirement_lock = asyncio.Lock()
        self.shutdown = asyncio.Event()
        self.connected = asyncio.Event()
        self.generation = 0
        self.speech_clients = set()
        self.control_clients = set()
        self.tasks = set()
        self.capture_active = False
        self.can_standby = False
        self.engine_failed = False
        self.engine_failure_seq = 0
        self.start_outstanding = False
        self.engine_cleanup = None
        self.recover_error = None
        self._cleanup_active = False
        self.received_segments = 0
        self.received_event = asyncio.Event()
        self.speech_error = None
        self.delivery_error = None
        self.undelivered = []
        self.recording = 0
        self.started = None
        self.execution = None
        self.selected_pipeline = None
        self.clean_stop = False
        self.abandoned = False
        self.delivery = None
        self.unanswered = None  # A start or stop that waits for the engine.
        self.cut_off = False
        self.shutdown_deadline = None
        self.drain = None
        self.shutdown_error = None
        self.shut_down = None  # The answer of a shutdown that has ended.
        self.answering = set()  # Requests that have been read and wait for their answer.
        self.engine_completion = None
        self.completion_task = None
        self.completion_error = None
        self.capture_closed_event = asyncio.Event()
        self.stop_ack_task = None
        self.stop_error = None

    async def publish(self, **changes):
        self.state.update(changes)
        if not self.subscribers:
            return
        data = status_line(self.state)
        for queue in tuple(self.subscribers):
            if queue.full():
                queue.get_nowait()
            queue.put_nowait(data)

    def persist(self, name):
        save(self.state_path, json.dumps({'engine': name}))

    def spec(self, name=None):
        return engine_spec(name or self.state['engine'], self.config['engines'])

    async def engine_output(self, proc, generation):
        try:
            while line := await proc.stdout.readline():
                if generation != self.generation:
                    continue
                try:
                    obj = json.loads(line)
                except Exception as exc:
                    await self._fail_engine(proc, generation, f'engine protocol: {exc}')
                    if generation != self.generation or self.proc is not proc:
                        return
                    continue
                ident = obj.get('id')
                future = self.pending.get(ident)
                if future and not future.done():
                    if obj.get('state') == 'transcribing':
                        self.clean_stop = not obj.get('ended')
                    future.set_result(obj)
                    # Arm before the next line. An unsolicited error can follow the
                    # recording ack before start() resumes and sets this flag.
                    if obj.get('state') == 'recording':
                        self.capture_active = True
                elif (ident is None and obj.get('state') == 'idle'
                      and obj.get('type') is None and obj.get('standby') is True):
                    self.can_standby = True
                elif obj.get('type') == 'completion':
                    if self.completion_task is not None and self.engine_completion is not None and not self.engine_completion.done():
                        self.engine_completion.set_result(obj)
                    else:
                        await self.capture_closed()
                        if self.engine_completion is not None and not self.engine_completion.done():
                            self.engine_completion.set_result(obj)
                elif obj.get('type') == 'usage':
                    await self.publish(usage=obj.get('usage', obj))
                elif obj.get('type') == 'warning' and isinstance(obj.get('warning'), str):
                    await self.publish(error=obj['warning'])
                elif obj.get('state') == 'transcribing':
                    await self.capture_closed()
                elif obj.get('state') == 'error':
                    await self._fail_engine(proc, generation, obj.get('error'))
                    if generation != self.generation or self.proc is not proc:
                        return
        except Exception as exc:
            if generation == self.generation:
                await self._fail_engine(proc, generation, f'engine protocol: {exc}')
        finally:
            await proc.wait()
            await self._close_group(proc)
            if generation == self.generation:
                for future in self.pending.values():
                    if not future.done():
                        future.set_exception(RuntimeError('engine exited before acknowledgement'))
                self.pending.clear()
                if self.engine_completion is not None and not self.engine_completion.done():
                    self.engine_completion.set_result({'state': 'error', 'error': 'engine exited before completion'})
                if self.proc is proc:
                    self.proc = None
                    self.capture_active = False
                    await self.publish(state='error', connected=False, error=f'engine exited {proc.returncode}')

    def _begin_cleanup(self):
        self.engine_failure_seq += 1
        if self.engine_cleanup is None or self.engine_cleanup.done():
            self.engine_cleanup = asyncio.get_running_loop().create_future()

    def _end_cleanup(self):
        cleanup = self.engine_cleanup
        if cleanup is not None and not cleanup.done():
            cleanup.set_result(True)

    def _settle_pending(self, error):
        for future in list(self.pending.values()):
            if not future.done():
                future.set_result({'state': 'error', 'error': error or 'engine failed'})

    def _arm_recovery(self, error):
        """Keep the stopped recording's transcript, but finish in error, not idle."""
        self.recover_error = error or 'engine failed'
        loop = asyncio.get_running_loop()
        if self.engine_completion is None or self.engine_completion.done():
            self.engine_completion = loop.create_future()
        if self.completion_task is None or self.completion_task.done():
            self.completion_task = self.task(self.finish_recording(self.engine_completion))

    async def _wait_engine_cleanup(self):
        cleanup = self.engine_cleanup
        if cleanup is not None:
            await cleanup

    async def _fail_engine(self, proc, generation, error):
        """Publish an engine failure only after the microphone is closed.

        A graceful stop lets the xAI engine finalize the WAV under XDG_STATE_HOME.
        Kill only if that acknowledgement does not arrive in time. A start that
        has been sent but not yet acknowledged can already be capturing; the
        flag alone is not proof the microphone is closed.
        """
        if generation != self.generation:
            return
        if self._cleanup_active:
            return
        if not self.capture_active and not self.start_outstanding:
            await self.publish(state='error', error=error)
            return
        self._cleanup_active = True
        self._begin_cleanup()
        self.engine_failed = True
        try:
            outcome, ack_state = await self._graceful_stop_from_reader(proc, generation)
            if outcome != 'superseded':
                if outcome == 'acked' and ack_state == 'transcribing':
                    self._arm_recovery(error)
                else:
                    # No completion will follow; an action may already be waiting for one.
                    if self.engine_completion is None:
                        self.engine_completion = asyncio.get_running_loop().create_future()
                    if not self.engine_completion.done():
                        self.engine_completion.set_result({'state': 'error', 'error': error})
                self.capture_active = False
                self.engine_failed = False
                self.capture_closed_event.set()
                await self.publish(state='error', error=error)
            self._settle_pending(error)
        finally:
            self._cleanup_active = False
            self._end_cleanup()

    async def _graceful_stop_from_reader(self, proc, generation):
        """Caller is engine_output, the only stdout reader. Returns (outcome, ack state).

        Any non-object or unexpected reply falls through to the kill fallback.
        This function does not raise.
        """
        if generation != self.generation or self.proc is not proc:
            return 'superseded', None
        if not proc.stdin or proc.returncode is not None:
            await self.kill()
            return 'killed', None
        ident = uuid.uuid4().hex
        try:
            proc.stdin.write((json.dumps({'command': 'stop', 'id': ident}) + '\n').encode())
            await proc.stdin.drain()
            loop = asyncio.get_running_loop()
            deadline = loop.time() + ENGINE_ERROR_STOP_TIMEOUT
            while generation == self.generation and self.proc is proc:
                remaining = deadline - loop.time()
                if remaining <= 0:
                    break
                line = await asyncio.wait_for(proc.stdout.readline(), remaining)
                if not line:
                    break
                obj = json.loads(line)
                if not isinstance(obj, dict):
                    break
                pending = self.pending.get(obj.get('id'))
                if pending is not None and not pending.done():
                    pending.set_result(obj)
                state = obj.get('state')
                if obj.get('id') == ident and state in ('transcribing', 'idle', 'stopped'):
                    return 'acked', state
                if obj.get('id') == ident:
                    break
                if obj.get('type') == 'completion' or state in ('transcribing', 'idle'):
                    return 'acked', state
        except Exception:
            pass
        if generation == self.generation and self.proc is proc:
            await self.kill()
            return 'killed', None
        return 'superseded', None

    def task(self, coroutine):
        task = asyncio.create_task(coroutine)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)
        return task

    async def spawn(self, *, target=None):
        spec = self.spec()
        self.generation += 1
        self.can_standby = False
        self.received_segments = 0
        self.speech_error = None
        command = [x.replace('{socket}', str(self.runtime/'speech.sock')) for x in spec['argv']]
        refuse_in_test(*command)
        self.connected.clear()
        name = self.state['engine']
        if spec['protocol'] == 'process' and name in ('parakeet', 'parakeet-classic'):
            self.listener = self.session = ListenerSession(buffered=name == 'parakeet', target=target)
        self.proc = remember(await asyncio.create_subprocess_exec(*command, stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE if spec['protocol'] == 'jsonl' else asyncio.subprocess.DEVNULL,
            stderr=None, start_new_session=True,
            env={**os.environ, 'GRUVE_LISTENER_HOME': str(listener_home()),
                 'GRUVE_ENGINE_ID': name, 'GRUVE_ENGINE_SETTINGS': str(self.home.root)}))
        proc = self.proc
        if spec['protocol'] == 'jsonl':
            self.task(self.engine_output(proc, self.generation))
        else:
            self.task(self.watch_process(proc, self.generation))
        if self.listener and self.listener.cancelled:  # Before there was a process to end.
            with contextlib.suppress(ProcessLookupError):
                proc.started.send_group(signal.SIGKILL)
        try:
            ready = self.listener.ready if self.listener else self.connected
            await asyncio.wait_for(ready.wait(), spec.get('connect_timeout', 60))
        except BaseException:
            await self.kill()
            raise
        if self.listener and self.listener.cancelled:
            return
        if self.listener and self.listener.error and not self.listener.eof.is_set():
            raise RuntimeError(self.listener.error)
        if proc.returncode is not None and self.listener is None:
            raise RuntimeError(f'engine exited {proc.returncode}')

    @staticmethod
    async def _close_group(proc):
        """A crashed engine can leave its recorder running, holding the microphone.

        Every engine leads its own process group, which outlives the leader.
        """
        for sig in (signal.SIGTERM, signal.SIGKILL):
            try:
                proc.started.send_group(sig)
                for _ in range(100):
                    await asyncio.sleep(.02)
                    proc.started.send_group(0)
            except ProcessLookupError:
                return
        print(f'engine group {proc.pid} survived SIGKILL; the microphone may still be open', file=sys.stderr, flush=True)

    async def watch_process(self, proc, generation):
        await proc.wait()
        await self._close_group(proc)
        if generation == self.generation and self.proc is proc:
            if self.listener is not None:
                session = self.listener
                if not session.ready.is_set():
                    # A fast child can exit while its authenticated reader is
                    # still waiting for create_subprocess_exec to return.
                    try:
                        await asyncio.wait_for(session.ready.wait(), 1)
                    except TimeoutError:
                        session.error = f'engine exited {proc.returncode} before connecting'
                        session.ready.set()
                        return
                if not session.stopping:
                    await self._listener_failed(session, f'engine exited {proc.returncode}')
                return
            self.proc = None
            self.capture_active = False
            error = f'engine exited {proc.returncode}'
            if self.delivering or not self.queue.empty():
                # A custom process may exit during its last filter. Keep its
                # script reservation until output drains, then report the exit.
                self.recover_error = error
                await self.publish(state='delivering', connected=False, error=error)
                self.completion_task = self.task(self.finish_recording(None))
            else:
                await self.publish(state='error', connected=False, error=error)

    async def _listener_failed(self, session, error):
        async with self.lock:
            if self.listener is session and not session.stopping:
                session.error = session.error or error
                await self._stop_listener()

    async def _stop_listener(self):
        session = self.listener
        session.cut_off = session.recorder_lost()
        session.stopping = True
        try:
            await self._finish_listener(self.proc, session)
        finally:
            session.settled.set()

    async def _finish_listener(self, proc, session):
        if proc.returncode is None:
            with contextlib.suppress(ProcessLookupError):
                proc.started.send_group(signal.SIGTERM)
            if problem := await self._wait_listener(proc, session):
                session.error = f'listener {problem} and was ended'
                if not session.eof.is_set():
                    session.error += '; the end may be missing'
                    if session.segments and self.history.enabled():
                        session.error += ', the text so far is in last-transcript.txt'
                with contextlib.suppress(ProcessLookupError):
                    proc.started.send_group(signal.SIGKILL)
                await proc.wait()
        else:
            session.error = session.error or f'engine exited {proc.returncode}'
        if proc.returncode:
            session.error = session.error or f'engine exited {proc.returncode}'
        try:
            await asyncio.wait_for(session.eof.wait(), 10)
        except TimeoutError:
            session.error = session.error or 'listener speech stream did not close'
        await self.kill()
        if session.cancelled:
            self.completion_task = self.task(self.finish_recording(None))
            return
        if session.error:
            self.completion_error = session.error
            if (session.segments and not self.history.enabled() and hasattr(self, "recovery")
                    and self.selected_pipeline and not self.selected_pipeline.action):
                text = ' '.join(session.segments)
                self.recovery.add(self.started, self.state["engine"], self.selected_pipeline.preset, text, text,
                                  incomplete=True)
            if session.segments is None:
                # Drain already queued Live phrases without blocking shutdown's deadline.
                self.recover_error = session.error
                self.completion_task = self.task(self.finish_recording(None))
            else:
                await self.publish(state='error', error=session.error)
            return
        if session.segments:
            await self.accept(' '.join(session.segments), session)
        await self.publish(state='delivering')
        self.completion_task = self.task(self.finish_recording(None))
        self.task(self.sound('stop'))

    async def _wait_listener(self, proc, session):
        """Wait while the listener works through its backlog; says why if it has to be ended."""
        now = asyncio.get_running_loop().time
        watch = Watch()
        while True:
            with contextlib.suppress(TimeoutError):
                await asyncio.wait_for(proc.wait(), .25)
                return None
            if self.state['state'] != 'transcribing' and (not session.recorders or session.recorder_lost()):
                await self.publish(state='transcribing')
            # Phrases can be far apart. Any line counts, so it could report progress itself.
            if reason := watch.stuck((processor_time(proc.pid), session.lines)):
                return reason
            if self.shutdown_deadline is not None and now() >= self.shutdown_deadline:
                return 'was still not finished at shutdown'

    async def cancel(self):
        """End the listener at once and deliver nothing more of its recording."""
        session = self.session
        owed = self.completion_task is not None and not self.completion_task.done()
        ending = session is not None and session.stopping and not session.settled.is_set()
        if session is None or not (self.listener is session or ending or owed):
            raise ValueError('no listener recording to cancel')
        session.cancelled = True
        session.ready.set()  # A start may still be waiting for it to connect.
        if self.listener is session and self.proc is not None and self.proc.returncode is None:
            with contextlib.suppress(ProcessLookupError):
                self.proc.started.send_group(signal.SIGKILL)
        if self.delivery is not None:
            self.delivery.cancel()
        async with self.lock:  # A stop in progress ends first, now that the listener is gone.
            if self.listener is session:
                await self._stop_listener()
            if self.completion_task is not None:
                await asyncio.shield(self.completion_task)
        return self.state.copy()

    def start_options(self, ident):
        return {}

    def draft_update(self, packet):
        """Only a recording that requested draft updates consumes them."""

    async def command(self, command, expected):
        if not self.proc or not self.proc.stdin:
            raise RuntimeError('engine is not running')
        ident = uuid.uuid4().hex
        future = asyncio.get_running_loop().create_future()
        self.pending[ident] = future
        try:
            options = self.start_options(ident) if command == 'start' else {}
            self.proc.stdin.write((json.dumps(dict(command=command, id=ident, **options))+'\n').encode())
            await self.proc.stdin.drain()
            timeout = self.spec().get('command_timeout', 180)
            if command == 'stop':
                # A synchronous engine can't read a queued stop while transcribing
                # a naturally closed capture. Only closure has a command deadline.
                closed = asyncio.create_task(self.capture_closed_event.wait())
                try:
                    done, _ = await asyncio.wait((future, closed), timeout=timeout,
                                                 return_when=asyncio.FIRST_COMPLETED)
                    if not done:
                        raise TimeoutError('stop acknowledgement timed out')
                finally:
                    closed.cancel()
                    await asyncio.gather(closed, return_exceptions=True)
                # It reads the stop once the recording is finished, however long that takes.
                await asyncio.wait((future, self.engine_completion), return_when=asyncio.FIRST_COMPLETED)
                try:
                    result = await asyncio.wait_for(future, self.spec().get('command_timeout', 180))
                except TimeoutError:
                    raise TimeoutError('engine finished the recording but never answered the stop') from None
            else:
                result = await asyncio.wait_for(future, timeout)
            accepted = (expected,) if isinstance(expected, str) else expected
            if result.get('state') not in accepted:
                raise RuntimeError(result.get('error', f'expected {accepted} acknowledgement, got {result}'))
            return result
        finally:
            self.pending.pop(ident, None)

    async def kill(self):
        # A shutdown deadline can expire while a stop is already terminating the
        # child. Retirement finishes regardless; the next kill waits for it.
        await asyncio.shield(self.task(self._retire_engine()))

    async def _retire_engine(self):
        async with self.retirement_lock:
            await self._retire()

    async def _retire(self):
        proc, self.proc = self.proc, None
        session, self.listener = self.listener, None
        stopping = self.stop_ack_task is not None and not self.stop_ack_task.done()
        self._settle_pending('engine terminated before acknowledgement')
        if self.engine_completion is not None and not self.engine_completion.done():
            self.engine_completion.set_result({'state': 'error', 'error': 'engine terminated before completion'})
        self.generation += 1
        self.engine_failed = False
        if proc and proc.returncode is None:
            with contextlib.suppress(ProcessLookupError):
                proc.started.send_group(signal.SIGTERM)
            try:
                # A connected listener may still be transcribing. Once shutdown's time has run out,
                # this must fit into the 20 s systemd leaves.
                late = self.shutdown_deadline is not None and asyncio.get_running_loop().time() >= self.shutdown_deadline
                flushing = session and self.speech_clients and not session.stopping and not late
                await asyncio.wait_for(proc.wait(), FLUSH_LIMIT if flushing else END_LIMIT)
            except asyncio.TimeoutError:
                with contextlib.suppress(ProcessLookupError):
                    proc.started.send_group(signal.SIGKILL)
                await proc.wait()
        if proc:
            await self._close_group(proc)
        # An unrelated take can publish while the old recorder is closing.
        # Keep ownership through process and process-group retirement.
        self.capture_active = False
        if session and self.speech_clients:
            # The final flush can still be in the socket after the process exits.
            with contextlib.suppress(TimeoutError):
                await asyncio.wait_for(session.eof.wait(), 1)
        for writer in tuple(self.speech_clients):
            writer.close()
        self.connected.clear()
        await self.publish(connected=False)
        if session and session.segments:
            # Also before a normal delivery: a shutdown deadline can cancel it.
            try:
                self.keep_transcript(' '.join(session.segments))
            except OSError as exc:
                # Only a backup: a normal stop still delivers the text.
                print(f'transcript backup failed: {exc}', file=sys.stderr, flush=True)
                if session.error:
                    session.error += f'; transcript not saved: {exc}'
        if stopping and not self.capture_closed_event.is_set():
            self.stop_error = self.stop_error or 'engine terminated before acknowledgement'
            self.capture_closed_event.set()

    async def start(self):
        if self.state['state'] in ('recording', 'connected'):
            return
        if any(task is not None and not task.done() for task in (self.completion_task, self.stop_ack_task)):
            raise RuntimeError('capture is closed but transcription/delivery is still busy')
        # Take one coherent snapshot before activating the microphone. Subsequent
        # pointer changes affect only future starts unless the service applies them.
        self.selected_pipeline = await asyncio.to_thread(self.home.resolve)
        self.execution = Execution(self.selected_pipeline)
        self.started = time.time()
        self.recording += 1
        self.session = None
        self.delivery_error = None
        self.undelivered = []
        self.clean_stop = False
        self.recover_error = None
        self.completion_error = None
        self.engine_completion = None
        self.completion_task = None
        self.stop_ack_task = None
        self.stop_error = None
        self.capture_closed_event.clear()
        await self.publish(state='starting', error=None)
        try:
            if self.proc and not self.connected.is_set():
                await self.kill()  # It could record, but no longer hand over any text.
            if not self.proc:
                await self.spawn()
            if self.session is not None and self.session.cancelled:
                await self.kill()
                await self.finish_recording(None)
                return
            if self.spec()['protocol'] == 'jsonl':
                self.start_outstanding = True
                failure_at_entry = self.engine_failure_seq
                try:
                    try:
                        await self.command('start', 'recording')
                    except Exception:
                        if self.engine_failure_seq == failure_at_entry:
                            raise
                        await self._wait_engine_cleanup()
                        return
                    # Hold the dispatch lock until cleanup has closed capture and
                    # published error. Releasing early lets toggle send a second start.
                    if self.engine_failure_seq != failure_at_entry or not self.proc:
                        await self._wait_engine_cleanup()
                        return
                    if self.completion_task is None:
                        self.capture_active = True
                        self.engine_failed = False
                        await self.publish(state='recording')
                finally:
                    self.start_outstanding = False
            else:
                # Rust provides no capture acknowledgement. Connection is the evidence we have.
                await self.publish(state='connected')
                self.capture_active = True
            if self.capture_active:
                await self.sound('start')
        except BaseException:
            await self.kill()
            raise

    async def capture_closed(self):
        if self.completion_task is not None:
            return
        self.capture_active = False
        if self.engine_completion is None:
            self.engine_completion = asyncio.get_running_loop().create_future()
        await self.publish(state='transcribing')
        self.completion_task = self.task(self.finish_recording(self.engine_completion))
        self.capture_closed_event.set()
        self.task(self.sound('stop'))

    async def request_stop(self):
        generation = self.generation
        try:
            result = await self.command('stop', ('transcribing', 'idle'))
            if generation != self.generation:
                return
            await self.capture_closed()
            if result['state'] == 'idle' and not self.engine_completion.done():
                self.engine_completion.set_result(result)
        except Exception as exc:
            # Retirement owns the microphone until the old process has exited.
            # A graceful error recovery instead owns the pending transcription.
            if generation != self.generation or self.recover_error:
                return
            self.stop_error = str(exc)
            await self.kill()
            await self.publish(state='error', error=self.stop_error)
            self.capture_closed_event.set()

    async def stop(self):
        if not self.capture_active:
            return
        if self.proc and self.spec()['protocol'] == 'jsonl':
            if self.engine_completion is None:
                self.engine_completion = asyncio.get_running_loop().create_future()
            self.stop_ack_task = self.task(self.request_stop())
            # Natural closure may precede the response to a queued explicit stop.
            await self.capture_closed_event.wait()
            if self.stop_error:
                raise RuntimeError(self.stop_error)
        elif self.listener is not None:
            await self._stop_listener()
            if self.completion_error and self.completion_task is None:
                raise RuntimeError(self.completion_error)
        else:
            await self.kill()  # Rust process exit proves capture stopped.
            await self.publish(state='delivering')
            self.completion_task = self.task(self.finish_recording(None))
            self.task(self.sound('stop'))

    async def _validate_completion(self, completion):
        """Wait for the engine's completion and for all the speech it announced."""
        result = await asyncio.shield(completion)
        error = None if result.get('state') == 'idle' else result.get('error', 'engine transcription failed')
        count = result.get('emitted_segments')
        if not isinstance(count, int) or isinstance(count, bool) or count < 0:
            raise SpeechMissing(error or 'completion requires nonnegative emitted_segments')
        async with asyncio.timeout(self.spec().get('command_timeout', 180)):
            while self.received_segments < count:
                if self.speech_error:
                    raise SpeechMissing(error or self.speech_error)
                if not self.connected.is_set():
                    raise SpeechMissing(error or 'engine disconnected before its final speech was received')
                self.received_event.clear()
                await self.received_event.wait()
        if error:
            raise RuntimeError(error)
        return result

    async def finish_recording(self, completion):
        warning = None
        try:
            if completion is not None:
                # No deadline here: the engine decides how long to retry
                # (pausable via the retry-paused flag), so completion can
                # legitimately take longer than any fixed timeout. Shutdown's
                # explicit drain budget remains the bound; it kills on expiry.
                warning = (await self._validate_completion(completion)).get('warning')
            await self.publish(state='delivering')
            await self.queue.join()
            if self.session is not None and self.session.cancelled:
                self.delivery_error = None
                await self.publish(state='idle', pipeline='idle', error='cancelled')
                return
            if self.delivery_error:
                raise RuntimeError('; '.join(filter(None, (self.recover_error, self.delivery_error))))
            if self.recover_error:
                await self.publish(state='error', error=self.recover_error)
            elif warning:
                await self.publish(state='idle', error='; '.join(filter(None, (self.state.get('error'), str(warning)))))
            else:
                await self.publish(state='idle')
        except Exception as exc:
            self.completion_error = str(exc) or 'transcription completion timed out'
            if isinstance(exc, (TimeoutError, SpeechMissing)):
                await self.kill()  # Its late speech must not reach the next recording.
            await self.queue.join()
            await self.publish(state='error', error=self.completion_error)

    async def sound(self, transition):
        command = self.config.get('sounds', {}).get(transition)
        if command:
            try:
                await run(command, '', 15)
            except Exception as exc:
                await self.publish(error=f'{transition} sound failed: {exc}')

    async def _find_recorders(self, session):
        # A process that has just been started still has the name of its parent.
        for _ in range(50):
            await asyncio.sleep(.02)
            if session.stopping or session.eof.is_set():
                return
            session.recorders = recorders(session.pid)
            if session.recorders:
                return

    async def speech(self, reader, writer):
        # Only the launched engine can write speech. Linux peer credentials prevent stray clients.
        pid, uid = peer(writer.get_extra_info('socket'))
        # create_subprocess_exec may still be completing when its child connects.
        for _ in range(100):
            if self.proc:
                break
            await asyncio.sleep(.01)
        if not self.proc or uid != os.getuid() or pid != self.proc.pid:
            writer.close()
            await writer.wait_closed()
            return
        session = self.listener
        if session is not None:
            session.pid = pid
            session.recorders = recorders(pid)  # It opens the microphone before it connects.
            if not session.recorders:
                self.task(self._find_recorders(session))
            session.ready.set()
        self.speech_clients.add(writer)
        self.connected.set()
        await self.publish(connected=True)
        try:
            while line := await reader.readline():
                if session is not None:
                    session.lines += 1
                obj = json.loads(line)
                if session is None and obj.get('label') == 'draft':
                    self.draft_update(obj)
                    continue
                if obj.get('label') != 'speech':
                    continue
                text = obj.get('text')
                if not isinstance(text, str):
                    raise ValueError('speech text must be a string')
                for key in ('start_ms', 'end_ms'):
                    if not isinstance(obj.get(key), (int, float)) or obj[key] < 0:
                        raise ValueError(f'invalid {key}')
                if obj['end_ms'] < obj['start_ms']:
                    raise ValueError('end_ms precedes start_ms')
                if text.strip():
                    if session is not None and session.segments is not None:
                        session.segments.append(text.strip())
                    else:
                        await self.accept(text.strip(), session, clip=checked(obj.get('clip')))
                self.received_segments += 1
                self.received_event.set()
        except Exception as exc:
            self.speech_error = f'speech: {exc}'
            if session is not None:
                session.error = self.speech_error
            self.received_event.set()
            await self.publish(pipeline='error', error=f'speech: {exc}')
        finally:
            self.speech_clients.discard(writer)
            writer.close()
            if session is not None:
                session.eof.set()
                if not session.stopping and self.listener is session:
                    session.error = session.error or 'listener speech stream closed unexpectedly'
                    self.task(self._listener_failed(session, session.error))
            if not self.speech_clients:
                self.connected.clear()
                self.received_event.set()
                await self.publish(connected=False)
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()

    def keep_transcript(self, text):
        # Last raw transcript survives any preset or input-method failure.
        if self.history.enabled():
            save(self.state_path.with_name('last-transcript.txt'), text)

    async def accept(self, text, session=None, *, target=None, clip=None, plan=None):
        """Queue speech with the recording it belongs to, for _permit_action."""
        owed = self.completion_task is not None and not self.completion_task.done()
        stray = (self.spec()['protocol'] == 'jsonl'
                 and not (self.capture_active or self.start_outstanding or owed))
        await self.queue.put(Phrase(text, self.recording, session, stray, target, clip, plan))

    async def _permit_action(self, phrase):
        """Refuse a command unless its recording was ended by an accepted stop.

        The microphone may have dropped before "never mind". Speech has its own
        socket and can arrive before the engine reports how the recording ended, so
        this waits for that report, and only then looks at the flags.
        """
        if phrase.stray:
            raise RuntimeError('speech arrived outside a recording; the command was not run')
        session = phrase.session
        lost = False
        if session is not None:
            if not session.stopping:
                if session.recorders:
                    lost = session.recorder_lost()
                else:
                    with contextlib.suppress(TimeoutError):
                        await asyncio.wait_for(session.eof.wait(), LIVE_ACTION_WAIT)
            if session.stopping:
                await session.settled.wait()
            lost = lost or session.cut_off or session.error
        elif self.spec()['protocol'] == 'jsonl':
            if self.engine_completion is None:
                self.engine_completion = asyncio.get_running_loop().create_future()
            result = await self._validate_completion(self.engine_completion)
            if self.received_segments != result['emitted_segments']:
                raise RuntimeError('engine sent more speech than it announced; the command was not run')
            lost = not self.clean_stop
        if phrase.recording != self.recording:
            raise RuntimeError('the recording of this command is over; it was not run')
        if lost or self.recover_error:
            raise RuntimeError('recording ended by itself; the command was not run')
        if self.cut_off:
            raise RuntimeError('shutdown ended the recording; the command was not run')

    async def _deliver(self, phrase):
        pipeline = phrase.plan or self.selected_pipeline or self.home.resolve()
        if pipeline.action:
            await self._permit_action(phrase)
        return await deliver(pipeline, phrase.text, self.publish)

    def _abandon(self):
        """Start no further recording, stage or delivery; undelivered text is saved on exit."""
        self.abandoned = True
        if self.unanswered is not None:
            self.unanswered.cancel()  # An engine that never answers would hold the lock for minutes.
        if self.delivery is not None:
            self.delivery.cancel()

    async def _until_abandoned(self, work, problem):
        self.unanswered = self.task(work)
        try:
            await self.unanswered
        except asyncio.CancelledError:
            if not self.abandoned:
                raise
            raise RuntimeError(f'{problem} at shutdown') from None
        finally:
            self.unanswered = None

    def _withheld(self, phrase):
        if self.abandoned:
            return 'shutting down; transcript kept but not delivered'
        if phrase.session is not None and phrase.session.cancelled:
            return 'cancelled'
        return None

    async def output(self):
        while True:
            phrase = await self.queue.get()
            self.delivering = True
            if not self.capture_active and not phrase.stray:
                await self.publish(state='delivering')
            try:
                # A later phrase must not replace one that never reached the screen.
                if self.history.enabled():
                    self.undelivered.append(phrase.text)
                unsaved = None
                try:
                    self.keep_transcript('\n'.join(self.undelivered))
                except OSError as exc:
                    unsaved = f'transcript backup failed: {exc}'
                if withheld := self._withheld(phrase):
                    raise RuntimeError(withheld)
                self.delivery = self.task(self._deliver(phrase))
                try:
                    warning = await self.delivery
                except asyncio.CancelledError:
                    withheld = self._withheld(phrase)
                    if not withheld or asyncio.current_task().cancelling():
                        raise
                    raise RuntimeError(withheld) from None
                finally:
                    self.delivery = None
                self.undelivered = self.undelivered[:-1]
                await self.publish(pipeline='idle', error=warning or unsaved)
            except Exception as exc:
                if not phrase.stray:  # Not a failure of the recording it arrived beside.
                    self.delivery_error = str(exc) or type(exc).__name__
                await self.publish(pipeline='error', error=str(exc))
            finally:
                self.delivering = False
                self.queue.task_done()

    def _check_selection(self):
        if (self.state['state'] not in ('idle', 'error') or self.capture_active
                or self.delivering or not self.queue.empty()
                or any(task is not None and not task.done() for task in
                       (self.completion_task, self.stop_ack_task, self.engine_cleanup))):
            raise ValueError('engine busy; stop capture before selecting an engine')

    def _cycle_target(self, step):
        if type(step) is not int or step not in (-1, 1):
            raise ValueError('engine-cycle step must be -1 or 1')
        names = engine_names(self.config['engines'])
        current = self.state['engine']
        if current not in names:
            return names[0 if step == 1 else -1]
        return names[(names.index(current) + step) % len(names)]

    def toggle_stops(self):
        return self.state['state'] in ('recording', 'connected', 'transcribing')

    async def drain_recordings(self):
        await self.queue.join()

    async def close_recordings(self):
        await self.kill()

    async def selected(self, name):
        await self.publish(engine=name, state='idle', pipeline='idle', error=None)

    def snapshot(self):
        return self.state.copy()

    async def dispatch(self, request):
        command = request.get('command')
        if command == 'status':
            return self.snapshot()
        if command == 'engines':
            return {'engines': engine_names(self.config['engines']), 'engine': self.state['engine']}
        if command == 'usage':
            # Unlocked: a stage reports usage while shutdown holds the lock and drains it.
            if not isinstance(request.get('usage'), dict):
                raise ValueError('usage must be an object')
            await self.publish(usage=request['usage'])
            return self.state.copy()
        if command == 'cancel':
            return await self.cancel()  # Unlocked: a stop can hold the lock for minutes.
        selecting = command in ('engine', 'engine-cycle', 'configure')
        if selecting:
            if self.lock.locked():
                raise ValueError('engine busy; stop capture before selecting an engine')
            self._check_selection()
        if command == 'shutdown':
            timeout = request.get('timeout', 180)
            import math
            if not isinstance(timeout, (int, float)) or isinstance(timeout, bool) or not math.isfinite(timeout) or timeout <= 0:
                raise ValueError('shutdown timeout must be a positive finite number')
            # Counts from now, as systemd does: a stop can hold the lock for minutes.
            loop = asyncio.get_running_loop()
            self.shutdown_deadline = min(loop.time() + timeout, self.shutdown_deadline or math.inf)
            loop.call_at(self.shutdown_deadline, self._abandon)
            if self.drain is not None and not self.drain.expired():
                self.drain.reschedule(self.shutdown_deadline)
        async with self.lock:
            if (self.shutdown.is_set() or self.abandoned) and command != 'shutdown':
                raise RuntimeError('controller is shutting down')
            if command in ('start', 'stop', 'toggle'):
                if command == 'stop' or command == 'toggle' and self.toggle_stops():
                    if self.listener is not None:
                        await self.stop()  # It watches the deadline by itself, to keep the text so far.
                    else:
                        await self._until_abandoned(self.stop(), 'the engine had not confirmed the stop')
                else:
                    await self._until_abandoned(self.start(), 'the engine had not started')
            elif selecting:
                self._check_selection()
                name = self._cycle_target(request.get('step')) if command == 'engine-cycle' else request.get('name')
                if not isinstance(name, str) or not name:
                    raise ValueError('engine requires a name')
                self.spec(name)
                if command == 'configure':
                    from .selection import configure
                    change = configure(name, self.home.root, request)
                await self.kill()
                if command == 'configure':
                    change.commit(self.persist)
                else:
                    self.persist(name)
                self.stop_error = self.completion_error = self.delivery_error = self.recover_error = None
                self.stop_ack_task = self.completion_task = self.engine_completion = self.engine_cleanup = None
                await self.selected(name)
            elif command == 'shutdown':
                if self.shutdown_error:
                    raise RuntimeError(self.shutdown_error)
                if self.shut_down:  # Another request has already done it.
                    return self.shut_down
                self.cut_off = self.capture_active  # The speaker may have been about to cancel.
                try:
                    try:
                        async with asyncio.timeout_at(self.shutdown_deadline) as self.drain:
                            await self.stop()
                            if self.completion_task is not None:
                                await asyncio.shield(self.completion_task)
                            if self.stop_ack_task is not None:
                                await asyncio.shield(self.stop_ack_task)
                            await self.drain_recordings()
                            if self.stop_error:
                                raise RuntimeError(self.stop_error)
                            if self.completion_error or self.delivery_error:
                                raise RuntimeError(self.completion_error or self.delivery_error)
                            if self.proc:
                                await self.command('shutdown', 'stopped')
                    except TimeoutError:
                        self._abandon()
                        raise RuntimeError('shutdown drain timed out; unfinished work cancelled') from None
                    finally:
                        self.drain = None
                except Exception as exc:
                    self.shutdown_error = str(exc) or type(exc).__name__
                    raise
                finally:
                    await self.kill()
                    self.shut_down = self.state.copy()
                    self.shutdown.set()
            else:
                raise ValueError(f'unknown command: {command}')
        return self.state.copy()

    async def control(self, reader, writer):
        self.control_clients.add(writer)
        subscription = None
        disconnected = update = None
        try:
            request = json.loads(await asyncio.wait_for(reader.readline(), 10))
            if request.get('command') == 'subscribe':
                subscription = asyncio.Queue(maxsize=8)
                self.subscribers.add(subscription)
                subscription.put_nowait(status_line(self.snapshot()))
                disconnected = asyncio.create_task(reader.read(1))
                while True:
                    update = asyncio.create_task(subscription.get())
                    done, _ = await asyncio.wait((update, disconnected), return_when=asyncio.FIRST_COMPLETED)
                    if disconnected in done:
                        break
                    writer.write(update.result())
                    await writer.drain()
            else:
                self.answering.add(asyncio.current_task())
                try:
                    response = {'ok': True, 'result': await self.dispatch(request)}
                except Exception as exc:
                    busy_rejection = request.get('command') in ('start', 'toggle') and any(task is not None and not task.done() for task in (self.completion_task, self.stop_ack_task))
                    if request.get('command') in ('start', 'stop', 'toggle', 'shutdown') and not busy_rejection and not self.capture_active:
                        await self.publish(state='error', error=str(exc))
                    response = {'ok': False, 'error': str(exc)}
                if request.get('command') in ('start', 'stop', 'toggle', 'engine-cycle'):
                    writer.write(status_line(response))
                else:
                    writer.write((json.dumps(response)+'\n').encode())
                await writer.drain()
        except (ConnectionError, asyncio.TimeoutError, ValueError):
            pass
        finally:
            for task in (disconnected, update):
                if task is not None:
                    task.cancel()
            await asyncio.gather(*(task for task in (disconnected, update) if task is not None), return_exceptions=True)
            if subscription:
                self.subscribers.discard(subscription)
            self.control_clients.discard(writer)
            self.answering.discard(asyncio.current_task())
            writer.close()
            with contextlib.suppress(ConnectionError):
                await writer.wait_closed()

    async def serve(self):
        self.runtime.mkdir(parents=True, exist_ok=True, mode=0o700)
        if self.runtime.stat().st_uid != os.getuid() or self.runtime.is_symlink():
            raise RuntimeError('runtime directory must be owned by current user and not a symlink')
        self.runtime.chmod(0o700)
        lock = (self.runtime/'controller.lock').open('w')
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise RuntimeError('controller already running')
        servers = []
        worker = None
        try:
            for name, handler in (('speech.sock', self.speech), ('control.sock', self.control)):
                path = self.runtime/name
                path.unlink(missing_ok=True)
                servers.append(await asyncio.start_unix_server(handler, path=str(path), limit=64*1024*1024))
                path.chmod(0o600)
            worker = asyncio.create_task(self.output())
            loop = asyncio.get_running_loop()
            for sig in (signal.SIGTERM, signal.SIGINT):
                loop.add_signal_handler(sig, self.shutdown.set)
            await self.publish()
            print('gruve READY (idle; capture requires start)', file=sys.stderr, flush=True)
            await self.shutdown.wait()
        finally:
            self._abandon()
            # Close speech clients before waiting for the servers themselves.
            await self.close_recordings()
            if self.answering:  # Each has its answer now, or is refused as soon as it is its turn.
                await asyncio.wait(self.answering, timeout=2)
            for writer in tuple(self.control_clients):
                writer.close()
            for server in servers:
                server.close()
                await server.wait_closed()
            if worker:
                worker.cancel()
                with contextlib.suppress(asyncio.CancelledError):
                    await worker
                while not self.queue.empty():
                    self.undelivered.append(self.queue.get_nowait().text)
                if self.undelivered:
                    try:
                        self.keep_transcript('\n'.join(self.undelivered))
                    except OSError as exc:
                        print(f'{len(self.undelivered)} undelivered phrases not saved: {exc}', file=sys.stderr, flush=True)
            for task in tuple(self.tasks):
                task.cancel()
            if self.tasks:
                await asyncio.gather(*self.tasks, return_exceptions=True)
            for name in ('speech.sock', 'control.sock'):
                (self.runtime/name).unlink(missing_ok=True)
            lock.close()
