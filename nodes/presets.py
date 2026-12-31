"""Saved settings for a kind of node, for the editor. A graph never refers to one, it only has the values."""
from __future__ import annotations

import json

from . import mine
from .spec import INPUT, MISSING, NodeProblem


def _path():
    return mine.folder().parent / "node-presets.json"


def _read() -> dict:
    try:
        found = json.loads(_path().read_text(encoding="utf-8"))
        return found if isinstance(found, dict) else {}
    except (OSError, ValueError):
        return {}


def names(kind) -> list[str]:
    return sorted(_read().get(kind, {}), key=str.casefold)


def save(kind, name, values):
    """Keep these values under a name. A choice is kept by its name in the code. INPUT keeps the socket, never its wire."""
    name = " ".join(name.split())
    if not name:
        raise NodeProblem("Type a name for the preset.")
    every = _read()
    every.setdefault(kind, {})[name] = {key: _plain(value) for key, value in values.items() if value is not MISSING}
    _path().parent.mkdir(parents=True, exist_ok=True)
    mine.put(_path(), json.dumps(every, indent=2, ensure_ascii=False))


def forget(kind, name):
    every = _read()
    every.get(kind, {}).pop(name, None)
    mine.put(_path(), json.dumps(every, indent=2, ensure_ascii=False))


def load(spec, name) -> dict:
    """The values, without those whose property is gone or whose choice no longer exists."""
    made = {}
    for key, value in _read().get(spec.id, {}).get(name, {}).items():
        if field := spec.field(key):
            if isinstance(value, dict) and set(value) == {"choice"}:
                value = next((c for c in field.choices if getattr(c, "name", None) == value["choice"]), MISSING)
            elif value == {"input": True}:
                value = INPUT
            if value is not MISSING:
                made[key] = value
    return made


def _plain(value):
    if value is INPUT:
        return {"input": True}
    return {"choice": value.name} if hasattr(value, "name") and hasattr(value, "value") else value


__all__ = ["forget", "load", "names", "save"]
