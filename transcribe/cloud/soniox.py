"""Soniox asynchronous file transcription."""
from __future__ import annotations

import contextlib
from pathlib import Path
import sys

from . import compress, remote, selected
from ...core.engines import RECOGNITION, models
from ...core.signin.keys import load_key

HOST = "api.soniox.com"
PROVIDER = "soniox"
DEFAULT_MODEL = RECOGNITION[PROVIDER].model
TRIM_SILENCE = True


def preflight() -> str:
    return load_key("soniox")


def connect() -> remote.Link:
    return remote.Link(HOST)


def transcribe_recording(path: Path, timeout: float, key: str | None,
                         cleanup: contextlib.ExitStack, language: str, *, model=DEFAULT_MODEL,
                         poll_minimum=0.25) -> str:
    if model not in models(PROVIDER):
        raise ValueError("Unsupported Soniox model")
    if remote.duration(path, "Soniox") > 300 * 60:
        raise RuntimeError("Soniox recording exceeds 300 minutes")
    authorization = f"Bearer {key}"
    upload = remote.request(HOST, authorization, "POST", "/v1/files",
                            audio=compress.flac(path, cleanup),
                            multipart=True, timeout=timeout)
    file = "/v1/files/" + remote.identifier(upload, "Soniox upload")
    payload = {"file_id": upload["id"], "model": model}
    if language != "auto":
        payload["language_hints"] = [language]
    try:
        result = remote.request(HOST, authorization, "POST", "/v1/transcriptions",
                                payload=payload, timeout=timeout)
    except remote.NotAccepted:
        cleanup.callback(remote.delete, HOST, authorization, file)
        raise
    job = "/v1/transcriptions/" + remote.identifier(result, "Soniox submission")
    completed = remote.poll(HOST, authorization, job, timeout, 0.5, cleanup, file=file, minimum=poll_minimum)
    remote.check_model(cleanup, HOST, model, completed.get("model"))
    result = remote.request(HOST, authorization, "GET", job + "/transcript", timeout=timeout)
    return remote.text(result, "Soniox")


if __name__ == "__main__":
    sys.exit(selected.main(sys.modules[__name__]))
