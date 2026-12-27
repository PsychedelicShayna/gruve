"""Single-step, replay-aware HTTPS requests for file transcription providers."""
from __future__ import annotations

import contextlib
from email.utils import parsedate_to_datetime
import http.client
import json
from pathlib import Path
import re
import ssl
import sys
import threading
import time
from urllib.parse import quote
import uuid
import wave

from .. import retries

PROVIDERS = {
    "api.assemblyai.com": "AssemblyAI",
    "api.soniox.com": "Soniox",
    "api.openai.com": "OpenAI",
}
MAX_REPLY = 64 * 1024 * 1024

# Both polled providers still answered on a connection left unused for 40 s
# (checked 2026-12-23). Replace it well before that and never trust it longer.
REFRESH_AFTER = 20.0
TRUST_FOR = 30.0
CONNECT_TIMEOUT = 10.0
DELETE_TIMEOUT = 4.0  # Two attempts each for job and file, within the worker's 20 s cleanup window.


class _DeletionInterrupted(RuntimeError):
    """A transport interruption permits repeating this exact DELETE."""


class NotAccepted(RuntimeError):
    """The provider certainly has no job, so uploaded input can be deleted."""


class Refused(NotAccepted):
    """A definitive refusal, not an ambiguous submission or pending job."""

    def __init__(self, stage: str, status: int):
        if status == 429 and stage.startswith("Soniox "):
            super().__init__("Soniox capacity or rate limit")
        else:
            super().__init__(f"{stage} HTTP {status}")
        self.status = status


class _Retry(Exception):
    def __init__(self, status: int | None = None, after: float = 0):
        self.status = status
        self.after = after


def _usable(sock) -> bool:
    """False once the server has closed an idle connection or spoken out of turn."""
    sock.settimeout(0)
    try:
        sock.recv(1)
    except ssl.SSLWantReadError:
        return True
    except OSError:
        pass
    return False


class Link:
    """One connection for a whole dictation, opened while the person is speaking.

    It carries no audio before stop. Without a Link, each request connects anew.
    """

    active: dict[str, "Link"] = {}

    def __init__(self, host: str):
        self.host = host
        self.connection = None
        self.since = 0.0
        self.opening = None

    def __enter__(self):
        self.active[self.host] = self
        self.refresh()
        return self

    def __exit__(self, *_):
        self.active.pop(self.host, None)
        self._settle(wait=0)  # A connection still being opened closes when it is collected.
        self._drop()

    def refresh(self) -> None:
        """Call regularly while recording; replaces a connection the server may soon close."""
        if self.opening is not None:
            if self.opening[0].is_alive():
                return
            self._settle()
        if self.since and time.monotonic() - self.since < REFRESH_AFTER:
            return
        result = []
        thread = threading.Thread(target=self._open, args=(self.host, result), daemon=True)
        self.opening = thread, result
        thread.start()

    @staticmethod
    def _open(host, result):
        connection = http.client.HTTPSConnection(host, timeout=CONNECT_TIMEOUT)
        try:
            connection.connect()
        except Exception:
            connection.close()  # The request itself will connect, and report what is wrong.
        else:
            result.append((connection, time.monotonic()))

    def _settle(self, wait=CONNECT_TIMEOUT):
        if self.opening is None:
            return
        (thread, result), self.opening = self.opening, None
        thread.join(wait)
        # Without a replacement the old connection goes too: the network may have changed.
        self._drop()
        self.connection, self.since = result[0] if result else (None, time.monotonic())

    def _drop(self):
        connection, self.connection = self.connection, None
        if connection is not None:
            connection.close()

    def take(self, timeout):
        """The ready connection, or an unconnected one. The caller owns it until keep()."""
        self._settle()
        connection = self.connection
        if (connection is not None and time.monotonic() - self.since < TRUST_FOR
                and _usable(connection.sock)):
            self.connection = None
            connection.sock.settimeout(timeout)
            return connection
        self._drop()
        return http.client.HTTPSConnection(self.host, timeout=timeout)

    def keep(self, connection) -> None:
        self.connection = connection
        self.since = time.monotonic()


def _retry_after(value: str | None) -> float:
    if not value:
        return 0
    try:
        if value.isdecimal():
            return int(value)
        return max(0, parsedate_to_datetime(value).timestamp() - time.time())
    except (ValueError, TypeError, OverflowError, OSError):
        return 0


def _multipart(audio: Path, fields: dict | None) -> tuple[str, bytes, bytes]:
    boundary = "gruve" + uuid.uuid4().hex
    extension = "flac" if audio.suffix == ".flac" else "wav"
    prefix = "".join(
        f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'
        for name, value in (fields or {}).items()
    )
    prefix += (f'--{boundary}\r\nContent-Disposition: form-data; name="file"; '
               f'filename="dictation.{extension}"\r\nContent-Type: audio/{extension}\r\n\r\n')
    return (f"multipart/form-data; boundary={boundary}", prefix.encode(),
            f"\r\n--{boundary}--\r\n".encode())


def _response(response, stage: str, method: str) -> dict:
    status = response.status
    if not 200 <= status < 300:
        transient = status in (408, 429) or 500 <= status < 600
        if (method == "GET" and transient) or (method == "POST" and status == 429):
            raise _Retry(status, _retry_after(response.getheader("Retry-After")))
        if method == "POST" and (transient or 300 <= status < 400):
            raise RuntimeError(f"{stage} outcome unknown (HTTP {status})")
        raise Refused(stage, status)

    raw = response.read(MAX_REPLY + 1)
    if method == "POST":
        stage += " outcome unknown:"
    if len(raw) > MAX_REPLY:
        raise RuntimeError(f"{stage} oversized response")
    if response.length:
        # With an explicit read bound http.client does not raise on early EOF.
        raise http.client.IncompleteRead(raw)
    if not raw and method == "DELETE":
        return {}
    try:
        result = json.loads(raw)
    except (ValueError, RecursionError):
        result = None
    if not isinstance(result, dict):
        raise RuntimeError(f"{stage} malformed response")
    return result


def _attempt(host, authorization, method, path, stage, timeout, content_type, prefix, suffix, audio):
    sent = False
    try:
        with contextlib.ExitStack() as stack:
            size = 0
            if audio is not None:
                try:
                    size = audio.stat().st_size
                    source = stack.enter_context(audio.open("rb"))
                except OSError:
                    raise RuntimeError(f"{stage} audio unavailable") from None
            link = Link.active.get(host)
            connection = link.take(timeout) if link else http.client.HTTPSConnection(host, timeout=timeout)
            closing = stack.enter_context(contextlib.ExitStack())
            closing.callback(connection.close)
            connection.putrequest(method, path)
            connection.putheader("Authorization", authorization)
            connection.putheader("Accept", "application/json")
            if content_type:
                connection.putheader("Content-Type", content_type)
                connection.putheader("Content-Length", str(len(prefix) + size + len(suffix)))
            # Connect explicitly: after endheaders starts a POST can never be
            # retried on a socket failure, even if no body bytes were sent yet.
            if connection.sock is None:
                connection.connect()
            sent = True
            connection.endheaders()
            if prefix:
                connection.send(prefix)
            while size:
                try:
                    chunk = source.read(min(65536, size))
                except OSError:
                    raise RuntimeError(f"{stage} audio read failed") from None
                if not chunk:
                    raise RuntimeError(f"{stage} truncated audio")
                connection.send(chunk)
                size -= len(chunk)
            if suffix:
                connection.send(suffix)
            with connection.getresponse() as response:
                result = _response(response, stage, method)
                if link and response.isclosed() and not response.will_close:
                    closing.pop_all()
                    link.keep(connection)
                return result
    except ssl.SSLCertVerificationError:
        raise RuntimeError(f"{stage} TLS verification failed") from None
    except (OSError, http.client.IncompleteRead) as error:
        if method == "POST" and sent:
            raise RuntimeError(f"{stage} outcome unknown") from None
        if method != "DELETE" and not isinstance(error, ssl.SSLError):
            raise _Retry() from None
        if method == "DELETE" and not isinstance(error, ssl.SSLError):
            raise _DeletionInterrupted(f"{stage} connection failed") from None
        raise RuntimeError(f"{stage} connection failed") from None
    except (http.client.HTTPException, ValueError, OverflowError):
        reason = "outcome unknown" if method == "POST" and sent else "invalid HTTP exchange"
        raise RuntimeError(f"{stage} {reason}") from None


def request(host, authorization, method, path, *, payload=None, audio=None, multipart=False,
            fields=None, timeout=120, limit=None) -> dict:
    provider = PROVIDERS.get(host)
    if not provider:
        raise RuntimeError("Unsupported transcription host")
    if method == "POST":
        stage = "upload" if audio is not None and provider != "OpenAI" else "submission"
    else:
        stage = "deletion" if method == "DELETE" else "poll"
    stage = f"{provider} {stage}"
    content_type, prefix, suffix = "", b"", b""
    if multipart:
        content_type, prefix, suffix = _multipart(audio, fields)
    elif audio is not None:
        content_type = "application/octet-stream"
    elif payload is not None:
        content_type, prefix = "application/json", json.dumps(payload).encode()

    delay = retries.RETRY_BASE_DELAY
    throttled = 0
    limit = limit or retries.RetryLimit()
    while True:
        if method != "DELETE":
            limit.wait_while_paused()
        try:
            return _attempt(host, authorization, method, path, stage, timeout,
                            content_type, prefix, suffix, audio)
        except _Retry as retry:
            throttled = throttled + 1 if retry.status == 429 else 0
            if throttled >= 3:  # An exhausted quota answers the same way, forever.
                raise Refused(stage, 429) from None
            wait = max(delay, min(retry.after, retries.RETRY_AFTER_MAX))
            if limit.exceeded_by(wait):
                # A POST is retried only if it was never accepted. A poll says nothing
                # about its job, which may still be running and need its input.
                kind = NotAccepted if method == "POST" else RuntimeError
                reason = f"HTTP {retry.status}" if retry.status else "connection failed"
                raise kind(f"{stage} gave up retrying: {reason}") from None
            print(f"{stage} retrying in {wait:.0f}s", file=sys.stderr, flush=True)
            time.sleep(wait)
            delay = min(delay * 2, retries.RETRY_MAX_DELAY)


def delete(host, authorization, path) -> None:
    # Results have already been returned. Retrying a DELETE must never
    # resubmit audio, sleep on the transcription pause flag or hold up exit
    # for the full transcription retry window.
    for attempt in range(2):
        try:
            request(host, authorization, "DELETE", path, timeout=DELETE_TIMEOUT)
            return
        except Refused as error:
            if error.status == 404:
                return
            if error.status != 408 and not 500 <= error.status < 600:
                break
        except _DeletionInterrupted:
            pass
        except Exception:
            break
        if not attempt:
            time.sleep(.15)
    print(f"{PROVIDERS[host]} remote deletion failed", file=sys.stderr, flush=True)


def duration(path: Path, provider: str) -> float:
    try:
        with wave.open(str(path), "rb") as wav:
            return wav.getnframes() / wav.getframerate()
    except (OSError, EOFError, wave.Error, ZeroDivisionError):
        raise RuntimeError(f"{provider} invalid audio") from None


def identifier(result: dict, stage: str) -> str:
    value = result.get("id")
    if not isinstance(value, str) or not value.strip() or value in (".", ".."):
        raise RuntimeError(f"{stage} outcome unknown: missing ID")
    try:
        return quote(value, safe="")
    except UnicodeError:
        raise RuntimeError(f"{stage} outcome unknown: invalid ID") from None


def check_model(cleanup, host, requested, reported):
    """A provider can accept a retired id while serving a replacement."""
    if reported == requested:
        return
    # Only echo known model ids. Never copy arbitrary server data to the bar or logs.
    from ...core.engines import RECOGNITION
    provider = PROVIDERS[host]
    known = {item.model for item in RECOGNITION.values() if item.provider == provider.lower()}
    if isinstance(reported, str) and reported in known:
        cleanup.model_warning = f"{provider} used {reported} instead of {requested}"
    elif isinstance(reported, str) and re.fullmatch(r"[a-zA-Z0-9._-]{1,64}", reported):
        cleanup.model_warning = f"{provider} reported a different model for {requested}"
    else:
        cleanup.model_warning = f"{provider} did not confirm {requested}"


def text(result: dict, provider: str) -> str:
    value = result.get("text")
    if not isinstance(value, str):
        raise RuntimeError(f"{provider} missing transcript text")
    return value.strip()


def poll_delay(waited: float, longest: float, minimum: float = 0.25) -> float:
    """A tenth of the wait so far, so a short dictation is noticed almost at once."""
    return min(max(waited / 10, minimum), longest)


def poll(host, authorization, job, timeout, longest, cleanup, *, file=None, minimum=0.25) -> dict:
    """Only terminal jobs are safe to remove, including their input files."""
    started = time.monotonic()
    limit = retries.RetryLimit()  # For the whole job, failed requests included.
    while True:
        result = request(host, authorization, "GET", job, timeout=timeout, limit=limit)
        status = result.get("status")
        if status in ("queued", "processing"):
            delay = poll_delay(time.monotonic() - started, longest, minimum)
            if limit.exceeded_by(delay):
                raise RuntimeError(f"{PROVIDERS[host]} still {status} after {retries.RETRY_TIME_LIMIT // 60} minutes")
            time.sleep(delay)
            continue
        if status not in ("completed", "error", "failed"):
            raise RuntimeError(f"{PROVIDERS[host]} invalid job status")
        if file is not None:
            cleanup.callback(delete, host, authorization, file)
        cleanup.callback(delete, host, authorization, job)
        if status != "completed":
            raise RuntimeError(f"{PROVIDERS[host]} transcription failed")
        return result
