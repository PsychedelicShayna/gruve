"""Where files live on disk."""
import os
from pathlib import Path

PACKAGE = str(Path(__file__).resolve().parent / "python")


def python_path() -> str:
    """PYTHONPATH for programs we start that import this package too.

    An empty entry would mean their current folder, so none is passed on.
    """
    others = [path for path in os.environ.get("PYTHONPATH", "").split(os.pathsep) if path and path != PACKAGE]
    return os.pathsep.join([*others, PACKAGE])


def state_home() -> Path:
    return Path(os.environ.get("XDG_STATE_HOME", str(Path.home() / ".local/state")))
