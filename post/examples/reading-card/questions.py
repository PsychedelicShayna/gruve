"""Pick out the questions. A note without questions sends nothing, and the card gets None."""
import re

from gruve.post import Transcript


def process(said: Transcript) -> Transcript | None:
    sentences = re.split(r"(?<=[.!?])\s+", (said.text or "").strip())
    asked = [s for s in sentences if s.endswith("?")]
    return said.with_text("\n".join(asked)).with_data(section="question") if asked else None
