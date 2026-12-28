"""Say "note" first, and the rest goes into notes.md.

Everything else is pasted as usual.
Try: note buy oat milk
"""
from datetime import datetime

from gruve.nodes import *


def sort(text):
    """A note, or words to paste. The other one is None."""
    first, _, rest = text.partition(" ")
    if first.lower().strip(",.:") == "note":
        return rest, None
    return None, text


def make_line(note):
    return f"- {datetime.now():%d %b %H:%M}  {note}"


@graph
def process(heard):
    note, words = sort(heard)
    line = make_line(note)
    append(line, "notes.md")
    notify(line, "Noted")
    return paste(words)
