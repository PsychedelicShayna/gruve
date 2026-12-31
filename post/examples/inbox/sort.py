"""Sort the sentences into two piles. Each pile is a field of Piles, so each is an output of this node."""
from collections.abc import Iterator
from dataclasses import dataclass
import re


@dataclass
class Piles:
    calendar: str | None = None
    note: str | None = None


def process(said: str) -> Iterator[Piles]:
    for sentence in re.split(r"(?<=[.!?])\s+", said.strip()):
        if not sentence:
            continue
        dated = re.search(r"\b(today|tomorrow|next week)\b", sentence, re.I)
        # One sentence at a time. The field that is left as None sends nothing.
        yield Piles(calendar=sentence) if dated else Piles(note=sentence)
