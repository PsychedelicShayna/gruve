"""What finally happens to the words. A graph can end in none of these, in one, or in several."""
from __future__ import annotations

from .running import act, node


@node
def paste(said: str, keys: str = 'ctrl+shift+v') -> None:
    """Paste the words into the window in front. Use ctrl+v for windows that are not terminals."""
    act('paste', str(said), keys=keys)


@node
def type_out(said: str) -> None:
    """Type the words letter by letter, for windows that do not take a paste."""
    act('type', str(said))


@node
def copy(said: str) -> None:
    """Put the words on the clipboard, and do nothing else."""
    act('copy', str(said))


@node
def append(said: str, file: str = 'notes.md') -> None:
    """Add the words as a new line at the end of a file. The path starts at your folder."""
    act('append', str(said), file=file)


@node
def speak(said: str, voice: str = '') -> None:
    """Read the words out loud."""
    act('speak', str(said), voice=voice)


@node
def show(said: str, title: str = 'GRUVE') -> None:
    """Show the words in a notification."""
    act('show', str(said), title=title)
