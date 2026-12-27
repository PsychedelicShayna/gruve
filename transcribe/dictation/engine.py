"""Apply the standalone pause cutter to the service's one existing capture."""
import argparse
import contextlib
from dataclasses import replace
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace

from ...core.paths import state_home
from ...core.segmentation import Segmentation
from .. import batch
from ..follow import FollowingProvider
from . import __main__ as dictation, job
from .compose import MissingSegments
from ..retries import retry_paused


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
        self.pause_clock = retry_paused if self.provider != "local" else None
        return job.preflight(self.provider, self.model, self.language)

    async def recognize(self, session, emit):
        root = state_home() / "gruve" / "dictation"
        root.mkdir(mode=0o700, parents=True, exist_ok=True)
        options = SimpleNamespace(provider=self.provider, model=self.model, language=self.language,
                                  soft=self.settings.soft, hard=self.settings.hard, pause_db=self.settings.pause_db,
                                  wav=None, events=True,
                                  feed=session.feed, ready=session.ready, warn=session.warn, aborted=session.aborted)
        with tempfile.TemporaryDirectory(dir=root, ignore_cleanup_errors=True) as directory:
            async with dictation.Workers(options) as workers:
                return await dictation.dictate(options, Path(directory).resolve(), session.stop,
                                                emit, workers.recognize)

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
