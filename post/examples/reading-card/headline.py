"""Use the first sentence as the title."""
import re

from gruve.post import Transcript


def process(said: Transcript) -> Transcript:
    first = re.split(r"(?<=[.!?])\s+", (said.text or "").strip())[0]
    return said.with_text(first.rstrip(".")).with_data(section="headline")
