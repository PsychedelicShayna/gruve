"""The All rule hands us the results of both branches in wire order."""
from gruve.post import Value


def process(value: Value) -> Value:
    title, *questions = value.inputs
    lines = ["# " + (title.text or "Untitled note")]
    if questions:
        lines.extend(["", "Open questions"])
        lines.extend("- " + (item.text or "") for item in questions)
    return value.with_text("\n".join(lines)).with_data(count=len(questions))
