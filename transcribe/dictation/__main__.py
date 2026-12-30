"""One explicit GRUVE recording. Only the final transcript goes to stdout."""
import argparse
import asyncio
from asyncio.subprocess import DEVNULL, PIPE
import contextlib
import json
import os
from pathlib import Path
import shutil
import signal
import sys
import tempfile
import time
import wave

from ...core.process import remember
from ...core.paths import python_path, state_home
from .compose import Draft
from .job import PROVIDERS, choose_model, preflight
from .preview import window
from .revise import Decisions

CUTTER = Path(__file__).resolve().parents[2] / "hear/segments/target/release/gruve-segments"


async def terminate(process):
    if process.returncode is None:
        with contextlib.suppress(ProcessLookupError):
            # Every process launched here owns a new session. Include gruve-asr
            # when a local worker is still decoding on a cancelled request.
            process.started.send_group(signal.SIGKILL)
    await process.wait()


class Workers:
    """A ready connection for the next cut. Each busy worker owns its socket."""
    def __init__(self, options):
        self.options = options
        self.idle = []

    async def start(self):
        return remember(await asyncio.create_subprocess_exec(
            sys.executable, "-P", "-m", "gruve.transcribe.dictation.job",
            self.options.provider, self.options.language, self.options.model, stdin=PIPE, stdout=PIPE,
            env=dict(os.environ, PYTHONPATH=python_path()), start_new_session=True))

    async def __aenter__(self):
        self.owner = asyncio.current_task()
        self.idle.append(await self.start())
        return self

    async def __aexit__(self, kind, *_):
        for worker in self.idle:
            worker.stdin.close()
        try:
            if kind is None:
                async with asyncio.timeout(3):
                    await asyncio.gather(*(worker.wait() for worker in self.idle))
        except TimeoutError:
            pass
        finally:
            await asyncio.gather(*(terminate(worker) for worker in self.idle))

    async def recognize(self, options, path, accept):
        while self.idle and self.idle[-1].returncode is not None:
            self.idle.pop()
        worker = self.idle.pop() if self.idle else await self.start()
        accepted = False
        try:
            # Starting another process can yield to a stop or timeout.
            if cancelled(self.owner, options):
                raise asyncio.CancelledError
            # Cloud calls already enforce their own retry budget, excluding
            # retry-pause. Do not kill them on a shorter wall clock here.
            async with asyncio.timeout(150 if options.provider == "local" else None):
                worker.stdin.write((json.dumps(str(path)) + "\n").encode())
                await worker.stdin.drain()
                words = json.loads(await worker.stdout.readline())
                if isinstance(words, dict) and isinstance(words.get("warning"), str):
                    warn = getattr(options, "warn", None)
                    if warn:
                        warn(words["warning"])
                    else:
                        print(words["warning"], file=sys.stderr)
                    words = words.get("text")
                if not isinstance(words, str):
                    raise ValueError("Invalid response")
                accept(words)
                accepted = True
            # Remote deletion runs after the answer reaches the preview.
            async with asyncio.timeout(20):
                if await worker.stdout.readline() != b"ready\n":
                    raise ValueError("Missing cleanup acknowledgement")
        except BaseException as error:
            await terminate(worker)
            if accepted and isinstance(error, (OSError, TimeoutError, ValueError)):
                print("Provider cleanup failed", file=sys.stderr)
                return
            raise
        self.idle.append(worker)


async def feed_wave(path, output, stop, realtime):
    try:
        with wave.open(str(path)) as audio:
            if (audio.getnchannels(), audio.getframerate(), audio.getsampwidth()) != (1, 16000, 2):
                raise ValueError("Expected 16 kHz mono signed 16-bit WAV")
            start = time.monotonic()
            while not stop.is_set() and (data := audio.readframes(1024)):
                if realtime:
                    await asyncio.sleep(start + audio.tell() / 16000 - time.monotonic())
                output.write(data)
                await output.drain()
            if not stop.is_set() and audio.tell() != audio.getnframes():
                raise ValueError("Truncated WAV")
    finally:
        output.close()


async def microphone(output, stop):
    # Isolate the recorder from Ctrl-C so it can finish the word in progress.
    mic = remember(await asyncio.create_subprocess_exec(
        "pw-record", "--raw", "--rate", "16000", "--channels", "1",
        "--format", "s16", "-", stdin=DEVNULL, stdout=PIPE, start_new_session=True))

    requested = forced = received = False

    async def close():
        nonlocal requested, forced
        await stop.wait()
        await asyncio.sleep(0.32)
        if mic.returncode is None:
            mic.send_signal(signal.SIGINT)
            requested = True
            await asyncio.sleep(2)
            forced = mic.returncode is None
            await terminate(mic)

    closer = asyncio.create_task(close())
    try:
        while data := await mic.stdout.read(4096):
            received = True
            output.write(data)
            await output.drain()
        if not requested:
            raise RuntimeError("Microphone disconnected")
        code = await mic.wait()
        # pw-record can return 1 on a requested SIGINT after a full buffer.
        if forced or not received or code not in (0, 1, -signal.SIGINT):
            raise RuntimeError("Microphone failed to stop cleanly")
    finally:
        output.close()
        closer.cancel()
        await asyncio.gather(closer, return_exceptions=True)
        await terminate(mic)


async def capture(options, directory, draft, stop, submit):
    level = getattr(options, "pause_db", None)
    pause = [] if level is None else ["--level-db", str(level)]
    # A voice take ends on measured silence. Only the cutter counts it, from
    # samples it has read, so nothing here may stand in for a missing report.
    voice = getattr(options, "voice", None)
    quiet = ["--quiet"] if voice and getattr(options, "quiet", False) else []
    cutter = remember(await asyncio.create_subprocess_exec(
        CUTTER, *quiet, *pause, str(options.soft), str(options.hard), cwd=directory,
        stdin=PIPE, stdout=PIPE, start_new_session=True))
    if options.wav:
        source = asyncio.create_task(feed_wave(options.wav, cutter.stdin, stop, options.realtime))
    else:
        source = asyncio.create_task(getattr(options, "feed", microphone)(cutter.stdin, stop))
    source.add_done_callback(lambda _: cutter.stdin.close())
    try:
        async for line in cutter.stdout:
            event = json.loads(line)
            if event.get("type") == "quiet":
                if quiet:
                    voice(event)
                continue
            draft.heard(event)
            if event["state"] == "pending":
                submit(event["id"])
        await source
        if await cutter.wait():
            raise RuntimeError("Could not save recording")
    finally:
        source.cancel()
        await asyncio.gather(source, return_exceptions=True)
        await terminate(cutter)


def cancelled(owner, options):
    aborted = getattr(options, "aborted", None)
    return owner.cancelling() or (aborted is not None and aborted.is_set())


async def dictate(options, directory, stop, emit, request):
    owner = asyncio.current_task()
    draft = Draft(emit, resolve_corrections=getattr(options, "resolve_corrections", False))
    decisions = Decisions(draft) if getattr(options, "judge", False) else None
    slots = asyncio.Semaphore(1 if getattr(options, "provider", None) == "local" else 4)
    jobs = []
    replies = []

    async def transcribe(number, answered):
        def accept(words):
            draft.answer(number, words)
            if decisions:
                decisions.heard(number)
            answered.set()

        try:
            async with slots:
                # A worker can free its slot before the cancelled parent has
                # resumed from gather() to cancel this queue.
                if cancelled(owner, options):
                    raise asyncio.CancelledError
                await request(options, directory / f"{number}.wav", accept)
        except (ValueError, OSError, TimeoutError):
            print(f"Segment {number} failed", file=sys.stderr)
            # Its words will not arrive. Say so, or a spoken stop would wait
            # for them. An empty reply already arrives as an empty text.
            if voice := getattr(options, "voice", None):
                voice(dict(draft.pending[number], failed=True))
        finally:
            answered.set()

    def submit(number):
        answered = asyncio.Event()
        replies.append(answered)
        jobs.append(asyncio.create_task(transcribe(number, answered)))

    try:
        captured = False
        try:
            await capture(options, directory, draft, stop, submit)
            captured = True
        finally:
            if not asyncio.current_task().cancelling():
                await asyncio.gather(*(reply.wait() for reply in replies))
            if decisions:
                await decisions.close()
            if not captured:
                # An external preview must not submit the prefix that arrived
                # before a capture error, even if every closed file succeeded.
                end = max((entry["to"] for entry in draft.pending.values()), default=0)
                emit({"type": "segment", "id": max(draft.pending, default=0) + 1,
                      "from": end, "to": end, "state": "pending", "text": ""})
            draft.finish()
        text = draft.transcript()
        if getattr(options, "ready", None):
            options.ready(text)
        if not options.events:
            print(text, flush=True)
    except BaseException:
        # Cancellation can arrive while waiting for replies, after capture
        # closed. Cancel the entire queue before any semaphore slot reopens.
        for job in jobs:
            job.cancel()
        # Keep successful replies alongside the WAVs, including when capture
        # failed and no final transcript can safely be delivered.
        try:
            with os.fdopen(os.open(directory / "recovery.json",
                                   os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as stream:
                json.dump([dict(event, words=draft.raw.get(i), joined=draft.parts.get(i))
                           for i, event in draft.pending.items()], stream)
        except OSError:
            print("Could not save recovery text", file=sys.stderr)
        raise
    finally:
        await asyncio.gather(*jobs, return_exceptions=True)


async def run(options):
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    loop.add_signal_handler(signal.SIGINT, stop.set)
    loop.add_signal_handler(signal.SIGTERM, stop.set)
    if not CUTTER.is_file():
        raise RuntimeError(f"Build gruve-segments first ({CUTTER})")
    preflight(options.provider, options.model, options.language)
    root = state_home() / "gruve" / "dictation"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=root)).resolve()

    try:
        with window() if options.overlay else contextlib.nullcontext() as preview:
            def emit(event):
                if preview:
                    preview.update(event)
                if options.events:
                    print(json.dumps(event), flush=True)

            async with Workers(options) as workers:
                await dictate(options, directory, stop, emit, workers.recognize)
    except BaseException:
        print(f"Recording kept in {directory}", file=sys.stderr)
        raise
    shutil.rmtree(directory)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--wav", type=Path)
    source.add_argument("--mic", action="store_true", help="Record until Ctrl-C, including a 320 ms tail")
    parser.add_argument("--realtime", action="store_true", help="Pace WAV input as live speech")
    parser.add_argument("--provider", choices=PROVIDERS, default="soniox")
    parser.add_argument("--model", help="File model id for this provider")
    parser.add_argument("--language", default="en")
    parser.add_argument("--soft", type=int, default=8, help="Prefer a pause after this many seconds")
    parser.add_argument("--hard", type=int, default=15, help="Maximum batch seconds (5 to 30)")
    parser.add_argument("--resolve-corrections", action="store_true",
                        help="Keep the corrected weekday or month after an explicit spoken correction")
    parser.add_argument("--judge", action="store_true", help="Ask Jev on OpenRouter about adjoining text")
    parser.add_argument("--overlay", action="store_true", help="Show a revisable X11 preview")
    parser.add_argument("--events", action="store_true", help="Print preview JSON lines instead of final text")
    options = parser.parse_args()
    try:
        options.model = choose_model(options.provider, options.model, options.language)
    except ValueError as error:
        parser.error(str(error))
    if not 1 <= options.soft <= options.hard or not 5 <= options.hard <= 30:
        parser.error("require 1 <= soft <= hard and 5 <= hard <= 30")
    try:
        asyncio.run(run(options))
    except (RuntimeError, ValueError, OSError, EOFError, wave.Error) as error:
        sys.exit(str(error) or "Recording failed")


if __name__ == "__main__":
    main()
