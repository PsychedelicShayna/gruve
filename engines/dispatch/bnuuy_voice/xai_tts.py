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

import http.client
import io
import json
import os
from pathlib import Path
import tempfile
import time
import warnings
import wave

HOST = "api.x.ai"
MAX_TEXT_LENGTH = 15_000
MAX_AUDIO_BYTES = 128 * 1024 * 1024
_BUILTINS = (
    "carina", "zagan", "helix", "orion", "luna", "iris", "altair", "zenith",
    "perseus", "helios", "lux", "kepler", "rigel", "cosmo", "celeste", "ursa",
    "sirius", "lumen", "castor", "naksh", "atlas", "aurora", "liora", "ara",
    "eve", "leo", "rex", "sal",
)


class XaiTtsError(RuntimeError):
    """Safe provider failure, without response bodies or credential values."""


def _request(path: str, payload: dict | None = None) -> tuple[bytes, str]:
    from bnuuy_stt.auth.xai import access_token

    token = access_token()
    connection = http.client.HTTPSConnection(HOST, timeout=10 if payload is None else 900)
    try:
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
        limit = 1024 * 1024 if payload is None else MAX_AUDIO_BYTES
        raw = response.read(limit + 1)
        if len(raw) > limit:
            raise XaiTtsError("xAI TTS response exceeds size limit")
        content_length = response.getheader("Content-Length")
        if content_length is not None and int(content_length) != len(raw):
            raise XaiTtsError("xAI TTS returned an incomplete HTTP body")
        return raw, response.getheader("Content-Type", "").split(";", 1)[0].lower().strip()
    except (OSError, http.client.HTTPException, ValueError):
        raise XaiTtsError("xAI TTS transport failed") from None
    finally:
        connection.close()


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
        raw, _ = _request("/v1/tts/voices")
        data = json.loads(raw)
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


def _finish_streaming_wav(raw: bytes) -> bytes:
    """Resolve a streaming data-size sentinel only after complete HTTP receipt.

    Live xAI WAV (2026-09-09) uses data size 0x7fffffff and RIFF size
    0x80000023, not final lengths. Accept the usual unsigned sentinel too.
    Ordinary finite lengths are never repaired: truncation must still fail.
    """
    if raw[:4] != b"RIFF" or raw[8:12] != b"WAVE":
        return raw
    offset = 12
    while offset + 8 <= len(raw):
        size = int.from_bytes(raw[offset + 4:offset + 8], "little")
        if raw[offset:offset + 4] == b"data":
            if size not in {0x7fffffff, 0xffffffff}:
                return raw
            data_start = offset + 8
            declared_riff = int.from_bytes(raw[4:8], "little")
            if declared_riff not in {0xffffffff, (size + data_start - 8) & 0xffffffff}:
                raise XaiTtsError("xAI TTS returned inconsistent streaming WAV sizes")
            result = bytearray(raw)
            result[4:8] = (len(raw) - 8).to_bytes(4, "little")
            result[offset + 4:offset + 8] = (len(raw) - data_start).to_bytes(4, "little")
            return bytes(result)
        offset += 8 + size + (size & 1)
    return raw


def synthesize(text: str, voice: str, output_path: str | Path) -> Path:
    """Write validated PCM WAV; caller owns playback and process cancellation.

    Voice IDs are not restricted to the bundled roster: provider discovery may
    add built-ins or caller-specific voices. Never substitute another voice.
    """
    if not isinstance(text, str) or not text.strip() or len(text) > MAX_TEXT_LENGTH:
        raise ValueError("xAI TTS text must contain 1–15000 characters")
    if not isinstance(voice, str) or not voice.strip() or any(ord(char) < 32 for char in voice):
        raise ValueError("xAI TTS requires a voice ID")
    raw, content_type = _request("/v1/tts", {
        "text": text, "voice_id": voice, "language": "auto",
        "output_format": {"codec": "wav", "sample_rate": 24000},
    })
    if content_type not in {"audio/wav", "audio/x-wav", "audio/wave", "application/octet-stream"}:
        raise XaiTtsError("xAI TTS returned a non-WAV response")
    raw = _finish_streaming_wav(raw)
    try:
        with wave.open(io.BytesIO(raw), "rb") as audio:
            frames = audio.getnframes()
            frame_bytes = audio.getnchannels() * audio.getsampwidth()
            if (audio.getcomptype() != "NONE" or audio.getnchannels() not in {1, 2}
                    or audio.getsampwidth() not in {1, 2, 3, 4} or audio.getframerate() <= 0
                    or frames <= 0 or frames * frame_bytes > len(raw)
                    or len(audio.readframes(frames + 1)) != frames * frame_bytes):
                raise XaiTtsError("xAI TTS returned invalid or truncated WAV audio")
    except (wave.Error, EOFError):
        raise XaiTtsError("xAI TTS returned invalid WAV audio") from None
    path = Path(output_path)
    _atomic_write(path, raw)
    return path
