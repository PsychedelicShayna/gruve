"""Identify a running controls window, including when its owner has crashed."""
from contextlib import contextmanager
import fcntl
import os
import stat
import tempfile


def _open(path, flags):
    fd = os.open(path, flags | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    info = os.fstat(fd)
    if info.st_uid != os.getuid() or not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        os.close(fd)
        raise ValueError("Invalid menu lock")
    return fd


def _read(fd):
    parts = os.pread(fd, 128, 0).split()
    if len(parts) == 2 and all(v.isdigit() for v in parts):
        return tuple(v.decode("ascii") for v in parts)
    return None


def _held(path):
    try:
        with os.fdopen(_open(path, os.O_RDONLY), "rb") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_SH | fcntl.LOCK_NB)
            except BlockingIOError:
                return _read(file.fileno())
    except (OSError, ValueError):
        pass
    return None  # Missing or unlocked. Never trust the last contents on their own.


def current(runtime):
    return _held(runtime / "voice-controls.lock")


def _ensure(runtime):
    runtime.mkdir(parents=True, exist_ok=True, mode=0o700)
    if runtime.is_symlink() or runtime.stat().st_uid != os.getuid():
        raise ValueError("Invalid runtime directory")


@contextmanager
def auxiliary(runtime):
    """A desktop review or browser-launched Studio must never receive a paste.

    A separate lock lives exactly as long as the second process. Its presence
    has no effect on which window a repeated menu hotkey will raise.
    """
    _ensure(runtime)
    with tempfile.NamedTemporaryFile(dir=runtime, prefix=".studio-window-") as file:
        fcntl.flock(file, fcntl.LOCK_EX)
        file.write(f"{os.getpid()} 0\n".encode("ascii"))
        file.flush()
        yield


def auxiliary_pids(runtime):
    """Ignore a marker left behind by a crash, even after its PID is reused."""
    return {record[0] for path in runtime.glob(".studio-window-*") if (record := _held(path))}


@contextmanager
def register(runtime, window):
    """Register before mapping the dialog. A repeated shortcut raises the first instance."""
    _ensure(runtime)
    with os.fdopen(_open(runtime / "voice-controls.lock", os.O_RDWR | os.O_CREAT), "r+b") as file:
        try:
            fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield _read(file.fileno()) or ()
            return
        record = f"{os.getpid()} {int(window)}\n"
        file.truncate(0)
        file.write(record.encode("ascii"))
        file.flush()
        try:
            yield None
        finally:
            file.truncate(0)
