"""Pick out questions. A note without questions simply skips this branch."""
import re

from gruve.post import Value


def process(value: Value) -> tuple[Value, ...]:
    sentences = re.split(r"(?<=[.!?])\s+", (value.text or "").strip())
    return tuple(value.with_text(s).with_data(section="question")
                 for s in sentences if s.endswith("?"))
