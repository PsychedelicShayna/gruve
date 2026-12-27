"""One provider connection per worker. Sign-ins never cross the pipe."""
import contextlib
import json
from pathlib import Path
import select
import sys

from ...core.engines import models
from ..cloud import assemblyai, openai, selected, soniox, xai

PROVIDERS = ("soniox", "assemblyai", "xai", "openai", "local")


def choose_model(name, model, language):
    available = models(name)
    if name not in PROVIDERS or (model is not None and model not in available):
        raise ValueError(f"Unsupported file model for {name}")
    if name == "assemblyai" and language == "auto":
        raise ValueError("AssemblyAI needs a fixed language for short segments")
    # Preserve the standalone command's historical OpenAI default.
    return model or ("gpt-4o-mini-transcribe" if name == "openai" else available[0])


def recognizer(name, model, language):
    model = choose_model(name, model, language)
    if name == "local":
        from ..local.worker import LocalProvider
        return LocalProvider(model, language)
    if name == "openai":
        return openai.OpenAIProvider(model, language)
    if name == "xai":
        return xai
    return selected.FileProvider(soniox if name == "soniox" else assemblyai, model, language)


def preflight(name, model, language):
    model = choose_model(name, model, language)
    if name == "local":
        from ..local.worker import require_model, weights
        return require_model(model, language, weights.model_root())
    return recognizer(name, model, language).preflight()


def serve(provider, language, source, output):
    key = provider.preflight()
    # Short Soniox jobs can finish between the usual quarter-second polls.
    # AssemblyAI has a per-job request budget and keeps its existing floor.
    kwargs = {"poll_minimum": 0.06} if getattr(provider, "model", None) in models("soniox") else {}
    connect = getattr(provider, "connect", contextlib.nullcontext)
    with connect() as link:
        while True:
            # Only one request is outstanding on each pipe. The next filename
            # cannot be buffered until we have acknowledged cleanup.
            if not select.select([source], [], [], 10)[0]:
                if link is not None:
                    link.refresh()
                continue
            line = source.readline()
            if not line:
                return
            with contextlib.ExitStack() as cleanup:
                path = Path(json.loads(line))
                timeout = 120 if link is None else 20
                words = provider.transcribe_recording(path, timeout, key, cleanup, language, **kwargs)
                warning = getattr(cleanup, "model_warning", None)
                print(json.dumps({"text": words, "warning": warning} if warning else words),
                      file=output, flush=True)
            print("ready", file=output, flush=True)


if __name__ == "__main__":
    try:
        engine = recognizer(sys.argv[1], sys.argv[3] if len(sys.argv) > 3 else None, sys.argv[2])
        with contextlib.ExitStack() as cleanup:
            if hasattr(engine, "close"):
                cleanup.callback(engine.close)
            serve(engine, sys.argv[2], sys.stdin, sys.stdout)
    except Exception:
        sys.exit("Segment transcription failed")
