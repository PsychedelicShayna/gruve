"""Dictation engine that transcribes at pauses while you talk, so little is left to do after stop.

The batch host records and archives as for every engine. This one follows the growing file,
cuts it at pauses and has the pieces recognised meanwhile. If any of that fails, the archived
recording goes to the same provider in one request, so a dictation never depends on the pieces.
"""
import argparse
import asyncio
import contextlib
import importlib
from pathlib import Path
import sys
import tempfile
import threading
import time
from types import SimpleNamespace

from . import __main__ as dictation
from .preview import window
from .. import batch
from ...core.paths import state_home
from ...core.settings import config_path


def show_words() -> Path:
    """While this file exists, the words appear on the screen as they are recognised."""
    return config_path().with_name("show-words")


class Session:
    """One recording that is being transcribed while it is made."""

    def __init__(self, raw, options):
        self.raw = raw
        self.source = raw.open("rb")  # Stays readable when the recorder's file is gone.
        self.options = SimpleNamespace(**vars(options), feed=self.feed)
        self.text = self.error = None
        self.loop = asyncio.new_event_loop()
        self.stop = asyncio.Event()
        self.done = threading.Event()
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        try:
            self.text = self.loop.run_until_complete(self.work())
        except BaseException as error:  # Whatever it was, the whole recording is used instead.
            self.error = error
        finally:
            self.source.close()
            self.done.set()

    async def work(self):
        root = state_home() / "gruve" / "dictation"
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        # The archive keeps the recording; these pieces are copies.
        with tempfile.TemporaryDirectory(dir=root, ignore_cleanup_errors=True) as folder, \
                window() if show_words().exists() else contextlib.nullcontext() as preview:
            async with dictation.Workers(self.options) as workers:
                return await dictation.dictate(
                    self.options, Path(folder).resolve(), self.stop,
                    preview.update if preview else lambda event: None, workers.recognize)

    async def feed(self, output, stop):
        """Takes the place of a microphone: follow what the recorder writes."""
        try:
            while True:
                # Asked before reading: whatever is written until stop must still be read.
                ending = stop.is_set()
                if data := self.source.read(65536):
                    output.write(data)
                    await output.drain()
                elif ending:
                    return
                else:
                    await asyncio.sleep(0.03)
        finally:
            output.close()

    def end(self):
        with contextlib.suppress(RuntimeError):  # The loop may have closed.
            self.loop.call_soon_threadsafe(self.stop.set)

    def finish(self, timeout):
        self.end()
        if not self.done.wait(timeout):
            raise TimeoutError("the pieces took too long")
        if self.error is not None:
            raise self.error
        return self.text


class Segments:
    TRIM_SILENCE = False  # Pieces start and end with speech already.

    def __init__(self, provider, language, soft, hard):
        self.whole = importlib.import_module(f"gruve.transcribe.cloud.{provider}")
        self.options = SimpleNamespace(wav=None, provider=provider, language=language,
                                       soft=soft, hard=hard, events=True)
        self.session = None

    def preflight(self):
        return self.whole.preflight()

    def begin_capture(self, raw):
        self.close()
        # A missing cutter or a full disk must not cost the recording.
        try:
            self.session = Session(raw, self.options)
        except Exception as error:
            print(f"Not transcribing while recording: {error}", file=sys.stderr, flush=True)

    def transcribe_recording(self, path, timeout, key, cleanup, language):
        session, self.session = self.session, None
        if session is not None:
            started = time.monotonic()
            try:
                if text := session.finish(min(timeout, 60)):
                    print(f"Text {time.monotonic() - started:.2f} s after stop", file=sys.stderr, flush=True)
                    return text
                # Quiet speech can escape the cutter. Ask once more before calling it silence.
                print("No words in the pieces, checking the whole recording", file=sys.stderr, flush=True)
            except Exception as error:
                print(f"Using the whole recording: {error or type(error).__name__}", file=sys.stderr, flush=True)
        return self.whole.transcribe_recording(path, timeout, key, cleanup, language)

    def close(self):
        if self.session is not None:
            self.session.end()
            self.session = None


def main():
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--provider", choices=("xai", "soniox", "assemblyai"), default="xai")
    parser.add_argument("--soft", type=int, default=6)
    parser.add_argument("--hard", type=int, default=10)
    parser.add_argument("--language", default="en")
    own, rest = parser.parse_known_args()
    if not 1 <= own.soft <= own.hard or not 5 <= own.hard <= 30:
        parser.error("require 1 <= soft <= hard and 5 <= hard <= 30")
    sys.argv[1:] = [*rest, "--language", own.language]
    return batch.main(Segments(own.provider, own.language, own.soft, own.hard))


if __name__ == "__main__":
    raise SystemExit(main())
