"""What happens to the words outside of a graph. What leads to its end needs none of these: it comes out."""
from __future__ import annotations

from .running import act, node


@node
def paste(said: str) -> None:
    """Send the words where the graph's own result goes: into the window that you dictate to.

    For words that should go there from the middle of a graph, or from inside a node. GRUVE pastes
    them the way it is set to.
    """
    act('paste', str(said))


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
