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

from ...core.paths import python_path, state_home
from .compose import Draft
from .job import PROVIDERS

CUTTER = Path(__file__).resolve().parents[2] / "hear/segments/target/release/gruve-segments"


async def terminate(process):
    if process.returncode is None:
        with contextlib.suppress(ProcessLookupError):
            process.kill()
    await process.wait()


async def recognize(options, path, accept):
    worker = await asyncio.create_subprocess_exec(
        sys.executable, "-P", "-m", "gruve.transcribe.dictation.job",
        options.provider, options.language, str(path), stdin=DEVNULL, stdout=PIPE,
        env=dict(os.environ, PYTHONPATH=python_path()), start_new_session=True)
    try:
        async with asyncio.timeout(45):
            words = json.loads(await worker.stdout.readline())
            if not isinstance(words, str):
                raise ValueError("Invalid response")
            accept(words)
            await worker.wait()
    finally:
        await terminate(worker)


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
    mic = await asyncio.create_subprocess_exec(
        "pw-record", "--raw", "--rate", "16000", "--channels", "1",
        "--format", "s16", "-", stdin=DEVNULL, stdout=PIPE, start_new_session=True)

    async def close():
        await stop.wait()
        await asyncio.sleep(0.32)
        if mic.returncode is None:
            mic.send_signal(signal.SIGINT)
            await asyncio.sleep(2)
            await terminate(mic)

    closer = asyncio.create_task(close())
    try:
        while data := await mic.stdout.read(4096):
            output.write(data)
            await output.drain()
        if not stop.is_set():
            raise RuntimeError("Microphone disconnected")
    finally:
        output.close()
        closer.cancel()
        await asyncio.gather(closer, return_exceptions=True)
        await terminate(mic)


async def capture(options, directory, draft, stop, submit):
    cutter = await asyncio.create_subprocess_exec(
        CUTTER, str(options.soft), str(options.hard), cwd=directory,
        stdin=PIPE, stdout=PIPE, start_new_session=True)
    source = asyncio.create_task(
        feed_wave(options.wav, cutter.stdin, stop, options.realtime) if options.wav
        else microphone(cutter.stdin, stop))
    source.add_done_callback(lambda _: cutter.stdin.close())
    try:
        async for line in cutter.stdout:
            event = json.loads(line)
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


async def dictate(options, directory, stop, emit, request=recognize):
    draft = Draft(emit)
    slots = asyncio.Semaphore(4)
    jobs = []
    replies = []

    async def transcribe(number, answered):
        def accept(words):
            draft.answer(number, words)
            answered.set()

        try:
            async with slots:
                await request(options, directory / f"{number}.wav", accept)
        except (ValueError, OSError, TimeoutError):
            print(f"Segment {number} failed", file=sys.stderr)
        finally:
            answered.set()

    def submit(number):
        answered = asyncio.Event()
        replies.append(answered)
        jobs.append(asyncio.create_task(transcribe(number, answered)))

    try:
        await capture(options, directory, draft, stop, submit)
        await asyncio.gather(*(reply.wait() for reply in replies))
        text = draft.finish()
        if not options.events:
            print(text, flush=True)
    finally:
        await asyncio.gather(*jobs)


async def run(options):
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    loop.add_signal_handler(signal.SIGINT, stop.set)
    loop.add_signal_handler(signal.SIGTERM, stop.set)
    if not CUTTER.is_file():
        raise RuntimeError(f"Build gruve-segments first ({CUTTER})")
    PROVIDERS[options.provider].preflight()
    root = state_home() / "gruve" / "dictation"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(dir=root)).resolve()

    def emit(event):
        if options.events:
            print(json.dumps(event), flush=True)

    try:
        await dictate(options, directory, stop, emit)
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
    parser.add_argument("--language", default="en")
    parser.add_argument("--soft", type=int, default=8, help="Prefer a pause after this many seconds")
    parser.add_argument("--hard", type=int, default=15, help="Maximum batch seconds (5 to 30)")
    parser.add_argument("--events", action="store_true", help="Print preview JSON lines instead of final text")
    options = parser.parse_args()
    if not 1 <= options.soft <= options.hard or not 5 <= options.hard <= 30:
        parser.error("require 1 <= soft <= hard and 5 <= hard <= 30")
    try:
        asyncio.run(run(options))
    except (RuntimeError, ValueError, OSError, EOFError, wave.Error) as error:
        sys.exit(str(error) or "Recording failed")


if __name__ == "__main__":
    main()
