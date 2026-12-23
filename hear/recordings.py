"""Recordings kept on disk: the latest ones, and those that could not be transcribed."""
from __future__ import annotations

import fcntl
import os
from pathlib import Path
import shutil
import tempfile
import uuid

from ..core.paths import DICTATION, state_home

# Historical recording retention: persistent, disk-backed, never /tmp.
# Quantity matters more than age: keep at least this many recordings even if
# the byte budget is exceeded; failures get their own reserved minimum.
RECORDINGS_KEEP_MIN = 10
RECORDINGS_MAX_BYTES = 2 * 1024 * 1024 * 1024
FAILED_KEEP_MIN = 3


def recordings_dir() -> Path:
    directory = state_home() / DICTATION / "recordings"
    directory.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory.parent.chmod(0o700)
    directory.mkdir(mode=0o700, exist_ok=True)
    directory.chmod(0o700)
    return directory


def recording_stamp() -> str:
    import datetime
    stamp = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    return f"{stamp.replace(':', '-')}-{uuid.uuid4().hex[:8]}"


def prune_recordings() -> None:
    """Enforce the byte budget while never dropping below the slot minimum."""
    try:
        directory = recordings_dir()
    except Exception:
        return
    wavs = sorted(directory.glob("*.wav"), key=lambda p: p.stat().st_mtime_ns)
    if len(wavs) <= RECORDINGS_KEEP_MIN:
        return
    sizes = {p: p.stat().st_size for p in wavs}
    total = sum(sizes.values())
    # Newest RECORDINGS_KEEP_MIN are untouchable; only evict older overflow.
    protected = set(wavs[-RECORDINGS_KEEP_MIN:])
    for path in wavs:
        if path in protected:
            continue
        if total <= RECORDINGS_MAX_BYTES:
            break
        try:
            path.unlink()
            total -= sizes[path]
        except OSError:
            continue


def retain_failed_audio(audio: Path) -> Path:
    """Keep at most three failed WAVs / 128 MiB, private to this application."""
    directory = state_home() / DICTATION / "failed-audio"
    directory.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory.parent.chmod(0o700)
    directory.mkdir(mode=0o700, exist_ok=True)
    directory.chmod(0o700)
    limit = 128 * 1024 * 1024
    size = audio.stat().st_size
    if size > limit:
        raise RuntimeError("Failed recording exceeds retention byte limit")
    lock = os.open(directory / ".lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    try:
        os.fchmod(lock, 0o600)
        fcntl.flock(lock, fcntl.LOCK_EX)
        existing = sorted(directory.glob("failed-*.wav"), key=lambda path: path.stat().st_mtime_ns)
        sizes = {path: path.stat().st_size for path in existing}
        total = sum(sizes.values())
        while existing and (len(existing) >= FAILED_KEEP_MIN or total + size > limit):
            oldest = existing.pop(0)
            oldest.unlink()
            total -= sizes[oldest]
        fd, temporary = tempfile.mkstemp(prefix=".failed-", dir=directory)
        try:
            with os.fdopen(fd, "wb") as output, audio.open("rb") as source:
                os.fchmod(output.fileno(), 0o600)
                shutil.copyfileobj(source, output, 65536)
                output.flush()
                os.fsync(output.fileno())
            destination = directory / f"failed-{uuid.uuid4().hex}.wav"
            os.replace(temporary, destination)
            return destination
        finally:
            Path(temporary).unlink(missing_ok=True)
    finally:
        os.close(lock)


def retained_path(audio: Path) -> Path:
    try:
        return retain_failed_audio(audio)
    except Exception:
        # Pinning is optional; the original WAV is already archived.
        return audio
