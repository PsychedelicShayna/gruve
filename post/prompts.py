"""Read a prompt file that lies beside the code that uses it."""
from pathlib import Path
import sys


def prompt(path: str) -> str:
    """The text of a file, relative to the Python file that calls this. UTF-8.

    `prompt("system-prompt.md")` reads the file beside your node. In a Studio test it reads your
    unsaved edit of that file. It is only a file read: `Path(...).read_text()` works as well.
    """
    from ..core.files import read_prompt
    return read_prompt(Path(sys._getframe(1).f_globals["__file__"]).parent / path)
