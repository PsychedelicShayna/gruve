"""Lossless compression of a finished recording before it is uploaded."""
from __future__ import annotations

import contextlib
from pathlib import Path
import subprocess
import tempfile

# For each program. Hours of speech take seconds, and the uncompressed recording is still there.
TIMEOUT = 60


def flac(path: Path, cleanup: contextlib.ExitStack) -> Path:
    """A FLAC copy that `cleanup` removes, or `path` itself if neither encoder works in time.

    flac decodes what it wrote and compares, so a copy that differs is never used. It takes
    about 10 ms for a 17 s recording; ffmpeg takes about 95 ms and is only the fallback.
    """
    try:
        # The unchanged WAV may be an archive outside the capture workdir.
        workdir = getattr(cleanup, "workdir", path.parent)
        directory = Path(cleanup.enter_context(tempfile.TemporaryDirectory(dir=workdir)))
    except OSError:
        return path
    target = directory / "dictation.flac"
    for command in (["flac", "--silent", "--verify", "--force", "-5", "-o", str(target), str(path)],
                    ["ffmpeg", "-loglevel", "error", "-y", "-i", str(path), "-c:a", "flac", str(target)]):
        try:
            subprocess.run(command, check=True, stdin=subprocess.DEVNULL,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=TIMEOUT)
            if 0 < target.stat().st_size < path.stat().st_size:
                return target
        except (OSError, subprocess.SubprocessError):
            continue
    return path
