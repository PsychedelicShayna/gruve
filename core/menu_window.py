"""Identify a running controls window, including when its owner has crashed."""
from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import stat

# The installed tree this process was started from. An install switches a link to a new tree, so a
# window that is still open keeps running the tree it was started from.
RELEASE = str(Path(__file__).resolve().parents[1])


def _open(runtime, flags):
    fd = os.open(runtime / "voice-controls.lock", flags | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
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


def current(runtime):
    try:
        with os.fdopen(_open(runtime, os.O_RDONLY), "rb") as file:
            try:
                fcntl.flock(file, fcntl.LOCK_SH | fcntl.LOCK_NB)
            except BlockingIOError:
                return _read(file.fileno())
    except (OSError, ValueError):
        pass
    return None  # Missing or unlocked. Never trust the last contents on their own.


@contextmanager
def register(runtime, window):
    """Register before mapping the dialog. A repeated shortcut raises the first instance."""
    runtime.mkdir(parents=True, exist_ok=True, mode=0o700)
    if runtime.is_symlink() or runtime.stat().st_uid != os.getuid():
        raise ValueError("Invalid runtime directory")
    with os.fdopen(_open(runtime, os.O_RDWR | os.O_CREAT), "r+b") as file:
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
