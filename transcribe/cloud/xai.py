"""Batch dictation using xAI STT and local OAuth credentials."""
from __future__ import annotations

import contextlib
import http.client
import json
from pathlib import Path
import re
import sys
import threading
import uuid

from . import compress, remote
from .. import batch, retries
from ...core.signin import load, locked_store
from ...core.signin.xai import access_token, external_access_token

HOST = "api.x.ai"
TRIM_SILENCE = True


def connect() -> remote.Link:
    # An expired token takes about half a second to refresh. Doing it while the person speaks
    # hides that. The store's lock makes a transcription that starts sooner wait for this one.
    threading.Thread(target=_ready_token, daemon=True).start()
    return remote.Link(HOST)


def _ready_token() -> None:
    with contextlib.suppress(Exception):  # Transcription asks again, and reports what is wrong.
        access_token()


def provider_error_detail(raw: bytes, bearer: str) -> str:
    """Expose bounded provider diagnostics, never the response body or bearer."""
    try:
        response = json.loads(raw)
    except (ValueError, UnicodeError):
        return ""
    if not isinstance(response, dict):
        return ""
    error = response.get("error", response)
    if not isinstance(error, dict):
        return ""
    details = []
    for field in ("type", "code", "message"):
        value = error.get(field)
        if not isinstance(value, (str, int)):
            continue
        value = str(value).replace(bearer, "[redacted]") if bearer else str(value)
        value = re.sub(r"(?i)bearer\s+\S+", "Bearer [redacted]", value)
        value = re.sub(r"[A-Za-z0-9_./+=-]{32,}", "[redacted]", value)
        value = " ".join(value.split())
        value = "".join(char for char in value if char.isprintable())
        details.append(f"{field}={value[:240]}")
    return "; ".join(details)[:600]


def transcribe(path: Path, bearer: str, timeout: float = 120) -> str:
    boundary = "gruve" + uuid.uuid4().hex
    extension = "flac" if path.suffix == ".flac" else "wav"
    prefix = (f"--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\ngrok-stt\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"recording.{extension}\"\r\nContent-Type: audio/{extension}\r\n\r\n").encode()
    suffix = (f"\r\n--{boundary}--\r\n").encode()
    link = remote.Link.active.get(HOST)
    connection = link.take(timeout) if link else http.client.HTTPSConnection(HOST, timeout=timeout)
    try:
        connection.putrequest("POST", "/v1/stt")
        connection.putheader("Authorization", "Bearer " + bearer)
        connection.putheader("Content-Type", "multipart/form-data; boundary=" + boundary)
        connection.putheader("Content-Length", str(len(prefix) + path.stat().st_size + len(suffix)))
        connection.putheader("Accept", "application/json")
        connection.putheader("User-Agent", "gruve/0.1")
        connection.endheaders()
        connection.send(prefix)
        with path.open("rb") as audio:
            while chunk := audio.read(65536):
                connection.send(chunk)
        connection.send(suffix)
        response = connection.getresponse()
        raw = response.read(1048577)
        if not 200 <= response.status < 300:
            detail = provider_error_detail(raw, bearer)
            raise RuntimeError(f"xAI STT HTTP {response.status}" + (f": {detail}" if detail else ""))
        if len(raw) > 1048576:
            raise RuntimeError("Oversized xAI STT response")
        result = json.loads(raw)
        if not isinstance(result, dict) or not isinstance(result.get("text"), str):
            raise RuntimeError("xAI STT response missing text")
        if link and response.isclosed() and not response.will_close and not response.length:
            link.keep(connection)
            connection = None
        return result["text"].strip()
    finally:
        if connection is not None:
            connection.close()


def transcribe_with_retry(path: Path, bearer: str, timeout: float) -> str:
    """Transcribe, retrying with capped exponential backoff up to a time limit.
    While the retry-paused flag file exists the loop sleeps instead of
    attempting, so pause/resume never drops the recording.

    Unlike remote.request this also retries when xAI may have accepted the
    recording already. A second transcription costs less than lost speech, and
    only the one text returned here is delivered."""
    import time
    attempt = 0
    delay = retries.RETRY_BASE_DELAY
    limit = retries.RetryLimit()
    while True:
        limit.wait_while_paused()
        try:
            return transcribe(path, bearer, timeout)
        except Exception as error:
            attempt += 1
            # Only our own messages are known not to contain the bearer.
            reason = error if type(error) is RuntimeError else type(error).__name__
            if limit.exceeded_by(delay):
                raise RuntimeError(f"xAI gave up after {attempt} attempts: {reason}") from None
            print(f"transcribe attempt {attempt} failed ({reason}); retrying in {delay:.0f}s",
                  file=sys.stderr, flush=True)
            time.sleep(delay)
            delay = min(delay * 2, retries.RETRY_MAX_DELAY)


def preflight() -> None:
    # Never refresh or enroll before capture starts.
    if external_access_token() is None:
        with locked_store() as path:
            record = load(path)
            if record.get("quarantined") or not record.get("refresh_token"):
                raise RuntimeError("xAI login required: python -m gruve.core.signin login")


def transcribe_recording(path: Path, timeout: float, key: str | None,
                          cleanup: contextlib.ExitStack, language: str) -> str:
    return transcribe_with_retry(compress.flac(path, cleanup), access_token(), timeout)


if __name__ == "__main__":
    raise SystemExit(batch.main(sys.modules[__name__]))
