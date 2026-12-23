"""Independent xAI credentials. XOR/hex is reversible obfuscation, NOT security."""
from __future__ import annotations

import contextlib
import fcntl
import json
import os
from pathlib import Path
import tempfile
import time

from ..paths import DICTATION, PACKAGE, data_home

# Decodes sign-ins that are already stored. Changing it makes them unreadable.
_KEY = b"bnuuy-stt-obfuscation-v1"


def auth_path() -> Path:
    return data_home() / DICTATION / "auth.json"


@contextlib.contextmanager
def locked_store(timeout: float | None = None):
    path = auth_path()
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    path.parent.chmod(0o700)
    fd = os.open(path.parent / "auth.lock", os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    try:
        os.fchmod(fd, 0o600)
        if timeout is None:
            fcntl.flock(fd, fcntl.LOCK_EX)
        else:
            deadline = time.monotonic() + timeout
            while True:
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise RuntimeError("Timed out waiting for voice credential store") from None
                    time.sleep(min(0.05, max(0, deadline - time.monotonic())))
        yield path
    finally:
        os.close(fd)


def load(path: Path) -> dict:
    try:
        envelope = json.loads(path.read_text())
    except FileNotFoundError:
        raise RuntimeError(f"Not enrolled: run PYTHONPATH={PACKAGE} python3 -m gruve.core.signin login") from None
    try:
        if envelope["version"] != 1 or envelope["encoding"] != "xor-hex-v1":
            raise ValueError()
        encoded = bytes.fromhex(envelope["payload"])
        record = json.loads(bytes(value ^ _KEY[i % len(_KEY)] for i, value in enumerate(encoded)))
        if not isinstance(record, dict):
            raise ValueError()
        return record
    except (KeyError, TypeError, ValueError):
        raise RuntimeError("Invalid credential store; re-enroll") from None


def save(path: Path, record: dict) -> None:
    raw = json.dumps(record, separators=(",", ":")).encode()
    payload = bytes(value ^ _KEY[i % len(_KEY)] for i, value in enumerate(raw)).hex()
    envelope = {"version": 1, "encoding": "xor-hex-v1", "payload": payload}
    fd, name = tempfile.mkstemp(prefix=".auth-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as stream:
            os.fchmod(stream.fileno(), 0o600)
            json.dump(envelope, stream)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(name, path)
        directory = os.open(path.parent, os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        Path(name).unlink(missing_ok=True)
