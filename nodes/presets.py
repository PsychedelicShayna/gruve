"""Saved settings for a kind of node, for the editor. A graph never refers to one, it only has the values.

    {"paste": {"Terminal": {"values": {}, "choices": {"method": "CTRL_SHIFT_V"}, "inputs": []}}}

A choice is kept by its name in the code, and `inputs` are the properties that are read from a wire. They
stand apart from the values, because a value can be any JSON.
"""
from __future__ import annotations

from enum import Enum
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
    """Keep these values under a name. INPUT keeps the socket, never its wire."""
    name = " ".join(name.split())
    if not name:
        raise NodeProblem("Type a name for the preset.")
    kept = {"values": {}, "choices": {}, "inputs": []}
    for key, value in values.items():
        if value is INPUT:
            kept["inputs"].append(key)
        elif isinstance(value, Enum):
            kept["choices"][key] = value.name
        elif value is not MISSING:
            kept["values"][key] = value
    every = _read()
    every.setdefault(kind, {})[name] = kept
    _path().parent.mkdir(parents=True, exist_ok=True)
    mine.put(_path(), json.dumps(every, indent=2, ensure_ascii=False))


def forget(kind, name):
    every = _read()
    every.get(kind, {}).pop(name, None)
    mine.put(_path(), json.dumps(every, indent=2, ensure_ascii=False))


def load(spec, name) -> dict:
    """The values, without those whose property is gone or whose choice no longer exists."""
    kept = _read().get(spec.id, {}).get(name, {})
    made = {**kept.get("values", {}), **dict.fromkeys(kept.get("inputs", ()), INPUT)}
    for key, chosen in kept.get("choices", {}).items():
        if field := spec.field(key):
            made[key] = next((c for c in field.choices if isinstance(c, Enum) and c.name == chosen), MISSING)
    return {key: value for key, value in made.items() if spec.field(key) and value is not MISSING}


__all__ = ["forget", "load", "names", "save"]
