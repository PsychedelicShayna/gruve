"""One provider connection per process. Its sign-in never crosses the pipe."""
import contextlib
import json
from pathlib import Path
import sys

from ..cloud import assemblyai, soniox

PROVIDERS = {"soniox": soniox, "assemblyai": assemblyai}


def main(name, language, filename):
    provider = PROVIDERS[name]
    key = provider.preflight()
    with contextlib.ExitStack() as cleanup:
        cleanup.enter_context(provider.connect())
        words = provider.transcribe_recording(Path(filename), 20, key, cleanup, language)
        # Terminal job deletion can run after the answer is on screen.
        print(json.dumps(words), flush=True)


if __name__ == "__main__":
    try:
        main(*sys.argv[1:])
    except Exception:
        sys.exit("Cloud transcription failed")
