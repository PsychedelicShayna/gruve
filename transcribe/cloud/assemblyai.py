"""AssemblyAI STT-3.7 file transcription."""
from __future__ import annotations

import contextlib
from pathlib import Path
import sys
from urllib.parse import urlsplit

from . import compress, remote
from .. import batch
from ...core.signin.keys import load_key

HOST = "api.assemblyai.com"
TRIM_SILENCE = True
# At most 59 requests in any minute, even if every answer were instant. The limit is 60 for one transcript:
# https://www.assemblyai.com/docs/faq/what-are-my-concurrency-limits
POLL_LONGEST = 1.5


def preflight() -> str:
    return load_key("assemblyai")


def connect() -> remote.Link:
    return remote.Link(HOST)


def transcribe_recording(path: Path, timeout: float, key: str | None,
                         cleanup: contextlib.ExitStack, language: str) -> str:
    if not 0.16 <= remote.duration(path, "AssemblyAI") <= 36000:
        raise RuntimeError("AssemblyAI recording must be 160 ms to 10 hours")
    try:
        size = path.stat().st_size
    except OSError:
        raise RuntimeError("AssemblyAI audio unavailable") from None
    if size > 2_200_000_000:
        raise RuntimeError("AssemblyAI recording exceeds 2.2 GB")
    upload = remote.request(HOST, key, "POST", "/v2/upload", audio=compress.flac(path, cleanup),
                            timeout=timeout)
    url = upload.get("upload_url")
    try:
        parsed = urlsplit(url) if isinstance(url, str) else None
        valid = parsed and parsed.scheme == "https" and parsed.hostname and not any(c.isspace() for c in url)
    except ValueError:
        valid = False
    if not valid:
        raise RuntimeError("AssemblyAI invalid upload URL")
    payload = {"audio_url": url, "speech_models": ["assemblyai-stt-3-7"]}
    if language == "auto":
        payload["language_detection"] = True
    else:
        payload["language_code"] = language
    result = remote.request(HOST, key, "POST", "/v2/transcript", payload=payload, timeout=timeout)
    job = "/v2/transcript/" + remote.identifier(result, "AssemblyAI submission")
    return remote.text(remote.poll(HOST, key, job, timeout, POLL_LONGEST, cleanup), "AssemblyAI")


if __name__ == "__main__":
    sys.exit(batch.main(sys.modules[__name__]))
