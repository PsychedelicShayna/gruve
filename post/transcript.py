"""What flows along the wires of a graph: the transcript, and what nodes make of it."""
from __future__ import annotations

from collections.abc import Callable, Mapping
import copy
from dataclasses import dataclass, field, fields, is_dataclass, replace
from math import isfinite
from types import MappingProxyType


def freeze(value):
    """Copy even a read-only view. Its owner may still hold a writable reference."""
    if value is None or type(value) in (bool, int, str) or type(value) is float and isfinite(value):
        return value
    if isinstance(value, Mapping) and all(isinstance(k, str) for k in value):
        return MappingProxyType({key: freeze(v) for key, v in value.items()})
    if isinstance(value, (tuple, list)):
        return tuple(freeze(v) for v in value)
    raise TypeError("Use finite numbers, strings, booleans, None, lists or string-keyed maps for data.")


def plain(value):
    """Turn a frozen payload into ordinary JSON data without serializing its ancestry."""
    if isinstance(value, Mapping):
        return {key: plain(item) for key, item in value.items()}
    if isinstance(value, tuple):
        return [plain(item) for item in value]
    return value


@dataclass(frozen=True, slots=True)
class Transcript:
    """The words of a dictation, with what nodes add to them. A node that writes `said: Transcript` gets one.

    text:   the words. The source node carries what was dictated. None means "no words".
    data:   your own named fields, carried along the wire. Read-only: use with_data().
    ports:  the named outputs this left its node on. Empty for a plain return.
    origin: the name of the node it came from.
    inputs: what the node that made it received. After a join (when="all"), every arrival.

    A Transcript never changes. with_text() and with_data() return a new one.
    """
    text: str | None = None
    data: Mapping = field(default_factory=dict)
    ports: tuple[str, ...] = ()
    origin: str = ""
    inputs: tuple[Transcript, ...] = field(default=(), repr=False, compare=False)

    def __post_init__(self):
        if self.text is not None and not isinstance(self.text, str):
            raise TypeError("Transcript.text must be text or None.")
        if not isinstance(self.data, Mapping):
            raise TypeError("Transcript.data needs a mapping.")
        if not isinstance(self.ports, tuple) or not all(isinstance(p, str) and p for p in self.ports):
            raise TypeError("Give each output a nonempty name.")
        if not isinstance(self.inputs, tuple) or not all(isinstance(v, Transcript) for v in self.inputs):
            raise TypeError("Transcript.inputs needs a tuple of Transcripts.")
        object.__setattr__(self, "data", freeze(self.data))

    def with_text(self, text: str | None) -> Transcript:
        """The same transcript with other words. The data stays."""
        return replace(self, text=text)

    def with_data(self, **fields) -> Transcript:
        """The same transcript with named fields added or replaced."""
        return replace(self, data={**self.data, **fields})

    def map(self, function: Callable[[str], str | None]) -> Transcript:
        """Apply a function to the words, when there are words."""
        return self if self.text is None else self.with_text(function(self.text))

    def history(self):
        """Every earlier transcript this one came from, newest first, each once."""
        pending, seen = [self], set()
        while pending:
            item = pending.pop()
            if id(item) not in seen:
                seen.add(id(item))
                yield item
                pending.extend(reversed(item.inputs))


@dataclass(frozen=True, slots=True)
class Carried(Transcript):
    """A value that is not a Transcript, on a wire. Nodes never see this class. They get `value`.

    The runtime keeps one kind of thing on every wire, so that the origin, the history and what
    Studio shows work the same for a bool as for a transcript. `text` is the value when it is
    text, and `data` is the value as Studio shows it.
    """
    value: object = field(default=None, repr=False, compare=False)


def shown(value, depth=0):
    """A value as JSON for the screen. Anything unusual is shown by the name of its type."""
    if value is None or isinstance(value, (bool, int, str)):
        return value
    if isinstance(value, float):
        return value if isfinite(value) else str(value)
    if depth < 20:
        if isinstance(value, Transcript):
            return {"text": value.text, "data": shown(value.data, depth + 1)}
        if is_dataclass(value) and not isinstance(value, type):
            return {item.name: shown(getattr(value, item.name), depth + 1) for item in fields(value) if item.repr}
        if isinstance(value, Mapping):
            return {str(key): shown(item, depth + 1) for key, item in value.items()}
        if isinstance(value, tuple) and hasattr(value, "_asdict"):
            return shown(value._asdict(), depth + 1)
        if isinstance(value, (list, tuple, set, frozenset)):
            return [shown(item, depth + 1) for item in value]
        if annotations := getattr(type(value), "__annotations__", None):
            return {name: shown(getattr(value, name, None), depth + 1) for name in annotations}
    return type(value).__name__


def named(value) -> dict:
    """The fields of a value whose class declares them: a dataclass, a NamedTuple or any class with annotated fields."""
    if isinstance(value, Transcript) or value is None or isinstance(value, (str, bytes, int, float, bool, Mapping, list, tuple)) \
            and not hasattr(value, "_asdict"):
        return {}
    if is_dataclass(value) and not isinstance(value, type):
        return {item.name: getattr(value, item.name) for item in fields(value)}
    if hasattr(value, "_asdict"):
        return dict(value._asdict())
    return {name: getattr(value, name, None) for name in getattr(type(value), "__annotations__", {})}


def carry(value) -> Transcript:
    """Put any value on a wire. A Transcript goes as it is."""
    if isinstance(value, Transcript):
        return value
    text = value if isinstance(value, str) else None
    display = shown(value)
    data = display if isinstance(display, dict) else {} if isinstance(value, str) else {"value": display}
    ports = tuple(name for name, item in named(value).items() if item is not None)
    return Carried(text, data, ports, value=value)


def own(value):
    """A copy for one receiver, so that a node cannot change what another one gets."""
    if value is None or isinstance(value, (bool, int, float, str, bytes, Transcript)):
        return value
    try:
        return copy.deepcopy(value)
    except Exception:  # An open file or a task has no copy. The receivers share it.
        return value


def payload(item: Transcript):
    """What a node receives for something on a wire, before its parameter type is looked at."""
    return item.value if isinstance(item, Carried) else item


class NodeError(ValueError):
    """A mistake in how a node is written. Its message says what to write and holds none of your text."""
