import re

from gruve import *


@node(out=('note', 'aloud', 'page'))
def to_whom(said: str):
    """The first words say where the rest goes. No model is asked."""
    ways = {'note': r'(?:make a )?note(?: to self)?[,:]?\s+', 'aloud': r'(?:read|say)(?: this)? back[,:]?\s+'}
    for way, opening in ways.items():
        if found := re.match(opening, said, re.I):
            return Out(**{way: said[found.end():]})
    return Out(page=said)


@node
def by_address(said):
    """“Note to self …” goes in a file, “read back …” is spoken too, and the rest goes into your window."""
    return (
        way := to_whom(said),
        append(way.note, file='notes.md'),
        speak(way.aloud),
        # what is read back also lands in your window
        first(way.page, way.aloud),
    )[-1]
