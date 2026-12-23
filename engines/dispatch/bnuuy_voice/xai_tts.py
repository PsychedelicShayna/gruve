"""Native xAI TTS; credential rotation belongs exclusively to bnuuy_stt.auth.xai.

Sources checked 2026-09-09:
https://docs.x.ai/developers/model-capabilities/audio/text-to-speech
The rendered Voices table (omitted by its Markdown export) supplies all 28
built-ins below, including Altair, Kepler, and Zenith. The spelling is Eve,
not Eva. GET /v1/tts/voices is authoritative for the caller's current roster.
Native /v1/tts has also been used successfully with OAuth; /v1/audio/speech
and the CLI chat proxy are different, incompatible surfaces. No credentials
from those references are read here. An explicitly selected temporary token
file is handled by the shared accessor, never by a second refresh
implementation.
"""
from __future__ import annotations

from bisect import bisect_left
from collections.abc import Iterator
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import queue
import re
import struct
import tempfile
import threading
import time
import warnings

HOST = "api.x.ai"
MAX_TEXT_LENGTH = 15_000
MAX_AUDIO_BYTES = 128 * 1024 * 1024
RATE = 24_000
# One piece is playing or about to, so one more in flight is enough to stay ahead.
PARALLEL = 2
# PCM, mono, RATE, two bytes per sample.
_FORMAT = struct.pack("<HHIIHH", 1, 1, RATE, RATE * 2, 2, 16)
# After . ! ? or … and any closing quote or bracket, but not after a title or an initial;
# or at a line break. A list marker after the gap is matched too, so its own stop ends nothing.
_SENTENCE_END = re.compile(
    r"(?:(?<=[.!?…])(?<!\b[A-Z]\.)(?<!\bMr\.)(?<!\bMrs\.)(?<!\bMs\.)(?<!\bDr\.)(?<!\bProf\.)(?<!\bSt\.)(?<!\bvs\.)"
    r"(?<!e\.g\.)(?<!i\.e\.)\s+|(?<=[.!?…][\"'”’)\]])\s+|(?P<line>(?<!\s)\s*\n\s*))(?P<item>(?:[-*•]|#+|\d+[.)])\s+)?")
_BUILTINS = (
    "carina", "zagan", "helix", "orion", "luna", "iris", "altair", "zenith",
    "perseus", "helios", "lux", "kepler", "rigel", "cosmo", "celeste", "ursa",
    "sirius", "lumen", "castor", "naksh", "atlas", "aurora", "liora", "ara",
    "eve", "leo", "rex", "sal",
)


class XaiTtsError(RuntimeError):
    """Safe provider failure, without response bodies or credential values."""


def _open(connection, token: str, path: str, payload: dict | None = None):
    connection.request("GET" if payload is None else "POST", path,
                       None if payload is None else json.dumps(payload).encode(), {
                           "Authorization": f"Bearer {token}",
                           "Content-Type": "application/json",
                           "Accept": "application/json" if payload is None else "audio/wav",
                           "User-Agent": "bnuuy-voice/0.1",
                       })
    response = connection.getresponse()
    if not 200 <= response.status < 300:
        # Do not echo response bodies: servers may include submitted text or tokens.
        raise XaiTtsError(f"xAI TTS HTTP {response.status}")
    return response


def _token() -> str:
    from bnuuy_stt.auth.xai import access_token
    return access_token()


def _catalog() -> bytes:
    limit = 1024 * 1024
    connection = http.client.HTTPSConnection(HOST, timeout=10)
    try:
        response = _open(connection, _token(), "/v1/tts/voices")
        raw = response.read(limit + 1)
    except (OSError, http.client.HTTPException):
        raise XaiTtsError("xAI TTS transport failed") from None
    finally:
        connection.close()
    if len(raw) > limit:
        raise XaiTtsError("xAI TTS response exceeds size limit")
    if response.length:
        raise XaiTtsError("xAI TTS returned an incomplete HTTP body")
    return raw


def _voices(data: object) -> list[dict[str, str]]:
    if not isinstance(data, dict) or not isinstance(data.get("voices"), list):
        raise XaiTtsError("Invalid xAI voice catalog")
    result = []
    seen = set()
    for item in data["voices"]:
        if not isinstance(item, dict):
            raise XaiTtsError("Invalid xAI voice catalog entry")
        voice_id, name = item.get("voice_id"), item.get("name")
        if not all(isinstance(value, str) and value.strip() and
                   not any(ord(char) < 32 or ord(char) == 127 for char in value)
                   for value in (voice_id, name)):
            raise XaiTtsError("Invalid xAI voice catalog entry")
        if voice_id not in seen:
            result.append({"id": voice_id, "name": name})
            seen.add(voice_id)
    if not result:
        raise XaiTtsError("Empty xAI voice catalog")
    return result


def _cache_path() -> Path:
    return Path(os.environ.get("XDG_CACHE_HOME", str(Path.home() / ".cache"))) / "bnuuy-voice/xai-voices.json"


def _atomic_write(path: Path, raw: bytes) -> None:
    temporary = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, prefix=f".{path.name}.", delete=False) as stream:
            temporary = Path(stream.name)
            stream.write(raw)
        os.replace(temporary, path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def list_voices(*, refresh: bool = False, offline: bool = False) -> list[dict[str, str]]:
    """Discover voices, with a 24-hour cache and the full documented fallback.

    offline never accesses auth or HTTP. refresh bypasses cache freshness and
    propagates discovery errors, allowing explicit live acceptance checks.
    """
    cached = None
    fresh = False
    path = _cache_path()
    try:
        with path.open("rb") as stream:
            raw = stream.read(1024 * 1024 + 1)
        if len(raw) <= 1024 * 1024:
            data = json.loads(raw)
            cached = _voices(data)
            age = time.time() - float(data.get("fetched_at", 0))
            fresh = 0 <= age < 86400
    except (OSError, ValueError, TypeError, XaiTtsError):
        pass
    if offline or (fresh and not refresh):
        return cached or [{"id": name, "name": name.title()} for name in _BUILTINS]
    try:
        data = json.loads(_catalog())
        result = _voices(data)
    except (RuntimeError, OSError, ValueError) as error:
        if refresh:
            if isinstance(error, XaiTtsError):
                raise
            raise XaiTtsError("xAI voice discovery failed") from None
        warnings.warn("xAI voice discovery unavailable; using cached/documented voices", RuntimeWarning, stacklevel=2)
        return cached or [{"id": name, "name": name.title()} for name in _BUILTINS]
    data["fetched_at"] = time.time()
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        _atomic_write(path, json.dumps(data).encode())
    except OSError:
        warnings.warn("Unable to cache xAI voice catalog", RuntimeWarning, stacklevel=2)
    return result


def pieces(text: str) -> list[str]:
    """Split at sentence ends into pieces that grow.

    The wait for sound grows with the length of a request, so the first piece is short. Each
    later one is longer, because more is already playing by the time it is needed, and longer
    pieces leave fewer joins.

    A line break inside a paragraph is usually wrapping, and a stop before a digit or a small
    letter usually an abbreviation. Those are only used when no better place comes for long.
    """
    text = text.strip()
    result, start, target = [], 0, 40
    # Neither side of a split may be symbols alone: there would be nothing to say.
    spoken = [at for at, char in enumerate(text) if char.isalnum()]
    first, last = (spoken[0], spoken[-1]) if spoken else (len(text), 0)
    for gap in _SENTENCE_END.finditer(text):
        after = gap.end() if gap["item"] is None else gap.start("item")
        lines, following = text.count("\n", gap.start(), after), text[after]
        clear = (lines > 1 or lines and gap["item"]
                 or gap["line"] is None and not (following.islower() or following.isdigit()))
        if gap.start() - start >= (target if clear else max(target * 2, 300)) and first < gap.start() <= last:
            result.append(text[start:gap.start()])
            start, target = after, min(max(target * 2, 300), 1200)
            first = spoken[bisect_left(spoken, start)]
    if start < len(text):
        result.append(text[start:])
    return result


def _pcm(response) -> Iterator[bytes]:
    """Samples of a WAV response as they arrive. Fails on a body shorter than it declared.

    Live xAI WAV (2026-09-09) declares 0x7fffffff bytes of data because the length is not known
    yet, and ends with the connection. The usual unsigned marker is accepted too.
    """
    head, at, form = b"", 12, 0
    while head[at:at + 4] != b"data" or len(head) < at + 8:
        if len(head) >= at + 8:
            if head[at:at + 4] == b"fmt ":
                form = at
            size = int.from_bytes(head[at + 4:at + 8], "little")
            at += 8 + size + (size & 1)
            continue
        chunk = response.read1(4096)
        if not chunk or at > 4096:
            raise XaiTtsError("xAI TTS returned invalid WAV audio")
        head += chunk
    if head[:4] != b"RIFF" or head[8:12] != b"WAVE" or not form or head[form + 8:form + 24] != _FORMAT:
        raise XaiTtsError("xAI TTS returned audio in another format than requested")
    declared = int.from_bytes(head[at + 4:at + 8], "little")
    left = None if declared in {0x7fffffff, 0xffffffff} else declared
    chunk, total, odd = head[at + 8:], 0, b""
    while True:
        if left is not None:
            chunk = chunk[:left]
            left -= len(chunk)
        total += len(chunk)
        if total > MAX_AUDIO_BYTES:
            raise XaiTtsError("xAI TTS response exceeds size limit")
        # A sample split between two reads waits for its other half.
        whole = odd + chunk
        odd = whole[len(whole) & ~1:]
        if whole[:len(whole) & ~1]:
            yield whole[:len(whole) & ~1]
        if left == 0:
            break
        chunk = response.read1(65536)
        if not chunk:
            break
    # A finite length may be followed by chunks that are not audio, so only it is checked then.
    if left or odd or not total or (left is None and response.length):
        raise XaiTtsError("xAI TTS returned an incomplete HTTP body")


def _fetch(token: str, text: str, voice: str, output: queue.Queue) -> bool:
    """Put the samples in output, then None or the error. Tells whether all of them arrived."""
    try:
        with closing(http.client.HTTPSConnection(HOST, timeout=900)) as connection:
            for chunk in _pcm(_open(connection, token, "/v1/tts", {
                "text": text, "voice_id": voice, "language": "auto",
                "output_format": {"codec": "wav", "sample_rate": RATE},
            })):
                output.put(chunk)
    except XaiTtsError as error:
        output.put(error)
    except Exception:
        output.put(XaiTtsError("xAI TTS transport failed"))
    else:
        output.put(None)
        return True
    return False


def stream(text: str, voice: str) -> Iterator[bytes]:
    """Mono 16-bit PCM at RATE, from the first sentence on, while the rest is synthesised.

    Voice IDs are not restricted to the bundled roster: provider discovery may
    add built-ins or caller-specific voices. Never substitute another voice.
    """
    if not isinstance(text, str) or not text.strip() or len(text) > MAX_TEXT_LENGTH:
        raise ValueError("xAI TTS text must contain 1–15000 characters")
    if not isinstance(voice, str) or not voice.strip() or any(ord(char) < 32 for char in voice):
        raise ValueError("xAI TTS requires a voice ID")
    token = _token()
    waiting = [(piece, queue.Queue()) for piece in pieces(text)]
    outputs = [output for _, output in waiting]

    def work():
        while waiting:
            try:
                piece, output = waiting.pop(0)
            except IndexError:
                return
            if not _fetch(token, piece, voice, output):
                waiting.clear()  # Playback ends at this piece, so later ones would be paid for unheard.

    # Daemon threads: a cancelled or failed worker must not linger for its requests.
    for _ in range(min(PARALLEL, len(waiting))):
        threading.Thread(target=work, daemon=True).start()
    for output in outputs:
        while (chunk := output.get()) is not None:
            if isinstance(chunk, Exception):
                raise chunk
            yield chunk
