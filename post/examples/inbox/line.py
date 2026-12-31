"""Read the route set by an earlier function, if there is one."""
from gruve.post import Value


def process(value: Value) -> Value:
    mark = "Calendar" if "calendar" in value.ports else "Note"
    return value.with_text(f"{mark} · {value.text or ''}")
