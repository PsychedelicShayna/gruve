"""Put right what speech recognition spells wrong.

The names are in names.txt, next to this file.
Try: I opened grove in neo vim and looked at the jason
"""
import re

from gruve.nodes import *


def put_right(text, names):
    """A line of `names` looks like: grove, groove = GRUVE"""
    for line in filter(str.strip, names.splitlines()):
        heard, written = line.split("=")
        for word in filter(None, map(str.strip, heard.split(","))):
            text = re.sub(rf"\b{re.escape(word)}\b", written.strip(), text, flags=re.IGNORECASE)
    return text


@graph
def process(heard):
    # If the list is gone or wrong, your words arrive as they are.
    # A model could stand there, too:
    # within(ask(heard, "Fix the spelling.")) or heard
    names = prompt("names.txt")
    fixed = within(put_right(heard, names), seconds=1) or heard
    return paste(fixed)
