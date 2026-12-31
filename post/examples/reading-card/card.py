"""Two inputs, named by the parameters. The graph connects one wire to each, in this order."""
from gruve.post import Transcript


def process(title: Transcript, questions: Transcript | None) -> Transcript:
    lines = ["# " + (title.text or "Untitled note")]
    asked = (questions.text or "").splitlines() if questions else []
    if asked:
        lines.extend(["", "Open questions"])
        lines.extend("- " + line for line in asked)
    return title.with_text("\n".join(lines)).with_data(count=len(asked))
