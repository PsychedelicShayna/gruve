"""Mark each line with the pile it came from. `ports` names the output it left the sorter on."""
from gruve.post import Transcript


def process(said: Transcript) -> Transcript:
    mark = "Calendar" if "calendar" in said.ports else "Note"
    return said.with_text(f"{mark} · {said.text or ''}")
