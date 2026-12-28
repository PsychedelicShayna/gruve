"""Say "list", then the things with "next" between them.

Each of them becomes a line.
Try: list um oat milk next two lemons next bread
"""
import re

from gruve.nodes import *


def split(text):
    """The things of a list, or None and the words."""
    first, _, rest = text.partition(" ")
    if first.lower().strip(",.:") == "list":
        return re.split(r"\W*\bnext\b\W*", rest.rstrip(".")), None
    return None, text


def drop_fillers(text):
    return re.sub(r"\b(um|uh|er)\b\W*", "", text)


def begin_large(text):
    return text[:1].upper() + text[1:]


def make_bullets(things):
    return [f"- {thing}" for thing in things]


@graph
def polish(text):
    """A graph is a function, so others can use it."""
    clean = drop_fillers(text)
    return begin_large(clean)


@graph
def process(heard):
    things, words = split(heard)
    polished = each(polish, things)
    bullets = make_bullets(polished)
    sentence = polish(words)
    return paste(bullets or sentence)
