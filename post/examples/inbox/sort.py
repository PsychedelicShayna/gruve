"""Sort the sentences, keeping the position of each one in the original note."""
import re

from gruve.post import Value


def process(value: Value) -> tuple[Value, ...]:
    rows = []
    for index, sentence in enumerate(re.split(r"(?<=[.!?])\s+", (value.text or "").strip())):
        if not sentence:
            continue
        port = "calendar" if re.search(r"\b(today|tomorrow|next week)\b", sentence, re.I) else "note"
        rows.append(value.with_text(sentence).with_data(position=index + 1).to(port))
    return tuple(rows)
