"""Apply the standalone pause cutter to the service's one existing capture."""
import argparse
import contextlib
from dataclasses import replace
import os
from pathlib import Path
import subprocess
import struct
import sys
import tempfile
from types import SimpleNamespace

from ...core.paths import state_home
from ...core.segmentation import Segmentation
from .. import batch
from ..follow import FollowingProvider, show_words  # Also imported by the original settings menu.
from . import __main__ as dictation, job
from .compose import MissingSegments
from ..retries import retry_paused


def _cutter_has(feature):
    try:
        reply = subprocess.run([dictation.CUTTER, "--features"], input=b"", capture_output=True, timeout=2)
        return reply.returncode == 0 and feature in reply.stdout.split()
    except (OSError, subprocess.TimeoutExpired):
        return False


def _check_cutter():
    if not _cutter_has(b"level-db"):
        raise RuntimeError("Level pauses need a matching gruve-segments. Rebuild hear/segments in release mode.")


def _gaps(events, total):
    end = 0
    for entry in sorted(events, key=lambda event: event["from"]):
        if entry["from"] > end:
            yield end, entry["from"]
        end = max(end, entry["to"])
    if end < total:
        yield end, total


def _skipped_sound(source, events, floor):
    """Check up to 128 short windows. Ordinary silence between phrases is expected."""
    gaps = list(_gaps(events, source.tell() // 2))
    missed = sum(end - start for start, end in gaps)
    if not events or not missed:
        return missed
    # Alert on sound within 12 dB of the configured floor. Check each of
    # several positions per gap, skipping small gaps covered by the margins.
    threshold = (32768 * 10 ** ((floor - 12) / 20)) ** 2
    spans = [(a, b) for a, b in gaps if b - a >= 1600]
    if len(spans) > 128:
        spans = [spans[i * (len(spans) - 1) // 127] for i in range(128)]
    for index, (start, end) in enumerate(spans):
        # Share the budget across the whole take, including its last gap.
        quota = (index + 1) * 128 // len(spans) - index * 128 // len(spans)
        count = min(quota, 16, (end - start) // 512)
        for i in range(count):
            at = start + (end - start - 512) * (2 * i + 1) // (2 * count)
            pcm = os.pread(source.fileno(), 1024, 2 * at)
            if len(pcm) == 1024 and sum(n * n for (n,) in struct.iter_unpack("<h", pcm)) >= 512 * threshold:
                return missed
    return 0


class Segments(FollowingProvider):
    def __init__(self, provider, language="en", soft=None, hard=None, model=None):
        self.provider = provider
        self.model = job.choose_model(provider, model, language)
        self.language = language
        self.overrides = {k: v for k, v in (("soft", soft), ("hard", hard)) if v is not None}

    def preflight(self):
        if not dictation.CUTTER.is_file() or not os.access(dictation.CUTTER, os.X_OK):
            raise RuntimeError("Segmented requires the executable gruve-segments. Build hear/segments in release mode.")
        self.settings = replace(Segmentation.read(self.provider, os.environ.get("GRUVE_ENGINE_SETTINGS")),
                                **self.overrides)
        self.capture_options = self.settings.options
        self.SPEECH_ONLY = self.settings.speech_only
        if self.settings.pause_db is not None:
            _check_cutter()
        self.pause_clock = retry_paused if self.provider != "local" else None
        return job.preflight(self.provider, self.model, self.language)

    def quiet_evidence(self):
        # An older cutter would reject the option and lose the whole take.
        return _cutter_has(b"quiet")

    async def recognize(self, session, emit):
        root = state_home() / "gruve" / "dictation"
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        spans = []

        def progress(event):
            if event.get("state") == "pending":
                spans.append(event)
            emit(event)

        def ready(text):
            if self.settings.pause_db is not None:
                with contextlib.suppress(OSError):
                    missed = _skipped_sound(session.source, spans, self.settings.pause_db)
                    if missed:
                        session.warn(f"The pause floor skipped {missed / 16000:.1f} s. Check the local WAV for quiet words.")
            session.ready(text)

        options = SimpleNamespace(provider=self.provider, model=self.model, language=self.language,
                                  soft=self.settings.soft, hard=self.settings.hard, pause_db=self.settings.pause_db,
                                  wav=None, events=True, voice=getattr(session, "voice", None),
                                  quiet=getattr(session, "quiet", False),
                                  feed=session.feed, ready=ready, warn=session.warn, aborted=session.aborted)
        with tempfile.TemporaryDirectory(dir=root, ignore_cleanup_errors=True) as directory:
            async with dictation.Workers(options) as workers:
                return await dictation.dictate(options, Path(directory).resolve(), session.stop,
                                                progress if self.settings.pause_db is not None else emit,
                                                workers.recognize)

    def transcribe_recording(self, path, timeout, key, cleanup, language):
        try:
            # No detected speech is a valid result, even when the gate failed.
            return self.finish(timeout, cleanup)
        except MissingSegments:
            pass
        # Never concatenate a partial prefix with a retry. Use exactly the same
        # recognizer for the archived WAV if any part of the draft is missing.
        whole = job.recognizer(self.provider, self.model, language)
        with contextlib.ExitStack() as resources:
            if hasattr(whole, "close"):
                resources.callback(whole.close)
                whole.preflight()
            text = whole.transcribe_recording(path, timeout, key, cleanup, language)
        notice = f"Used the whole recording with {self.model} because a segment was unavailable"
        cleanup.model_warning = "; ".join(filter(None, (getattr(cleanup, "model_warning", ""), notice)))
        return text


def main():
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--provider", choices=job.PROVIDERS, default="xai")
    parser.add_argument("--model")
    parser.add_argument("--soft", type=int)
    parser.add_argument("--hard", type=int)
    parser.add_argument("--language", default="en")
    own, rest = parser.parse_known_args()
    try:
        segments = Segments(**vars(own))
        replace(Segmentation.read(segments.provider, os.environ.get("GRUVE_ENGINE_SETTINGS")), **segments.overrides)
    except ValueError as error:
        parser.error(str(error))
    sys.argv[1:] = [*rest, "--language", own.language]
    return batch.main(segments)


if __name__ == "__main__":
    raise SystemExit(main())
