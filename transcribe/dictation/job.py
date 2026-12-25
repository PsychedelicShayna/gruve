"""One provider connection per worker. Sign-ins never cross the pipe."""
import contextlib
import json
from pathlib import Path
import select
import sys

from ..cloud import assemblyai, openai, soniox, xai

PROVIDERS = {"soniox": soniox, "assemblyai": assemblyai, "xai": xai,
             "openai": openai.OpenAIProvider("gpt-4o-mini-transcribe", "en")}


def serve(provider, language, source, output):
    key = provider.preflight()
    # Short Soniox jobs can finish between the usual quarter-second polls.
    # AssemblyAI has a per-job request budget and keeps its existing floor.
    kwargs = {"poll_minimum": 0.06} if provider is soniox else {}
    with provider.connect() as link:
        while True:
            # Only one request is outstanding on each pipe. The next filename
            # cannot be buffered until we have acknowledged cleanup.
            if not select.select([source], [], [], 10)[0]:
                link.refresh()
                continue
            line = source.readline()
            if not line:
                return
            with contextlib.ExitStack() as cleanup:
                path = Path(json.loads(line))
                words = provider.transcribe_recording(path, 20, key, cleanup, language, **kwargs)
                print(json.dumps(words), file=output, flush=True)
            print("ready", file=output, flush=True)


if __name__ == "__main__":
    try:
        serve(PROVIDERS[sys.argv[1]], sys.argv[2], sys.stdin, sys.stdout)
    except Exception:
        sys.exit("Cloud transcription failed")
