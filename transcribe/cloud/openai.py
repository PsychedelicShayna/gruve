"""OpenAI file transcription, one model per engine process."""
from __future__ import annotations

import contextlib
from pathlib import Path
import sys

from . import compress, remote
from .. import batch
from ...core.engines import models
from ...core.signin.keys import load_key

HOST = "api.openai.com"
MODEL_KEYS = models("openai")
LIMIT = 25_000_000


def _prepare(path: Path, cleanup: contextlib.ExitStack) -> Path:
    audio = compress.flac(path, cleanup)
    with contextlib.suppress(OSError):
        if audio.stat().st_size <= LIMIT:
            return audio
    failed = ", and it could not be compressed" if audio == path else ""
    raise RuntimeError(f"recording too long for OpenAI (25 MB limit){failed}")


class OpenAIProvider:
    TRIM_SILENCE = True

    def __init__(self, model: str, language: str):
        if model not in MODEL_KEYS:
            raise ValueError("Unsupported OpenAI model")
        self.model = model
        self.language = language

    def preflight(self) -> str:
        return load_key("openai")

    def connect(self) -> remote.Link:
        return remote.Link(HOST)

    def transcribe_recording(self, path: Path, timeout: float, key: str | None,
                             cleanup: contextlib.ExitStack, language: str) -> str:
        audio = _prepare(path, cleanup)
        fields = {"model": self.model}
        if language != "auto":
            fields["languages[]" if self.model == "gpt-transcribe" else "language"] = language
        if self.model == "gpt-4o-transcribe-diarize":
            fields["chunking_strategy"] = "auto"
        try:
            result = remote.request(HOST, f"Bearer {key}", "POST",
                                    "/v1/audio/transcriptions", audio=audio, multipart=True,
                                    fields=fields, timeout=timeout)
            return remote.text(result, "OpenAI")
        except RuntimeError as error:
            raise RuntimeError(f"{self.model}: {error}") from None


if __name__ == "__main__":
    sys.exit(batch.main(OpenAIProvider, models=MODEL_KEYS))
