"""Sort the sentences into two piles. Each pile is a named output of this node."""
import re

from gruve.post import Outputs, Transcript


class Piles(Outputs):
    calendar: list[Transcript] | None = None
    note: list[Transcript] | None = None


def process(said: Transcript) -> Piles:
    calendar, note = [], []
    for index, sentence in enumerate(re.split(r"(?<=[.!?])\s+", (said.text or "").strip())):
        if not sentence:
            continue
        dated = re.search(r"\b(today|tomorrow|next week)\b", sentence, re.I)
        (calendar if dated else note).append(said.with_text(sentence).with_data(position=index + 1))
    return Piles(calendar=calendar, note=note)
