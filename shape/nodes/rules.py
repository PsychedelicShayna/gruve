"""What happens where several wires meet in one input.

Every rule here is ordinary Python. It gets the wires, takes what it wants from them, and what it
returns goes on. When it returns, it lets go of all its wires, and work that nobody wants stops.
"""
from __future__ import annotations

import time

from .envelope import Envelope
from .running import arrivals, rule


@rule
def first(*wires):
    """Take whichever arrives first. The others are told to stop.

    Something that fails or passes nothing on does not count as arriving.
    """
    for envelope in arrivals(wires):
        return envelope


@rule
def prefer(*wires):
    """Try them from the top. Only go on to the next if one gives nothing.

    A later one does not even start as long as an earlier one may still answer. So
    `prefer(polish, said)` never loses your words: if polishing fails, they go on as you said them.
    """
    for wire in wires:
        for envelope in wire:
            return envelope


@rule
def every(*wires):
    """Wait for all of them, and hand them on together, in the order of the wires.

    The node gets a tuple. One that gives nothing is left out. What comes from one wire is put in
    the order in which it was said, even if a later piece was ready sooner.
    """
    for wire in wires:
        wire.want()
    parts = tuple(envelope for wire in wires for envelope in sorted(wire, key=lambda envelope: envelope.order))
    if parts:
        return Envelope(tuple(part.value for part in parts), parts=parts, came_from=parts)


@rule
def queue(*wires):
    """Take each as it comes, one at a time. The next one waits until the node is done."""
    yield from arrivals(wires)


@rule(at_once=True)
def each(*wires):
    """Take each as it comes, all at once. The node runs once for each, side by side."""
    yield from arrivals(wires)


@rule
def within(*wires, seconds: float = 4):
    """Pass it on if it comes in time. Otherwise tell it to stop, and pass nothing on.

    `prefer(within(draft, seconds=4), said)` gives a model four seconds before your own words go.
    """
    yield from arrivals(wires, time.monotonic() + seconds)
