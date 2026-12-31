"""Read a prompt file that lies beside the code that uses it."""
from pathlib import Path
import sys


def prompt(path: str) -> str:
    """The text of a file, relative to the Python file that calls this. UTF-8.

    `prompt("system-prompt.md")` reads the file beside your node. In a Studio test it reads your
    unsaved edit of that file. It is only a file read: `Path(...).read_text()` works as well.
    The file must exist. A missing one is an error that names it.
    """
    from ..core.files import read_prompt
    caller = Path(sys._getframe(1).f_globals["__file__"])
    try:
        return read_prompt(caller.parent / path)
    except FileNotFoundError:
        raise FileNotFoundError(f'{caller.name} reads {path}, and there is no such file in {caller.parent.name}/. Create it, '
                                f'or write the text in the code: Conversation(system="...").') from None
