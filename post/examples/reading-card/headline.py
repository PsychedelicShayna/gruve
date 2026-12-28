"""Use the first sentence as the title."""
import re

from gruve.post import Value


def process(value: Value) -> Value:
    first = re.split(r"(?<=[.!?])\s+", (value.text or "").strip())[0]
    return value.with_text(first.rstrip(".")).with_data(section="headline")
