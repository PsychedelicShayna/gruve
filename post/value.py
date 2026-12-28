"""Values passed between post-processors. A missing arrival and an empty value are different."""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field, replace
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
class Value:
    """One arrival. Return None to send nothing, or Value(None) to send data without words."""
    text: str | None = None
    data: Mapping = field(default_factory=dict)
    ports: tuple[str, ...] = ()
    origin: str = ""
    inputs: tuple[Value, ...] = field(default=(), repr=False, compare=False)

    def __post_init__(self):
        if self.text is not None and not isinstance(self.text, str):
            raise TypeError("Value.text must be text or None.")
        if not isinstance(self.data, Mapping):
            raise TypeError("Value.data needs a mapping.")
        if not isinstance(self.ports, tuple) or not all(isinstance(p, str) and p for p in self.ports):
            raise TypeError("Give each output port a nonempty name.")
        if not isinstance(self.inputs, tuple) or not all(isinstance(v, Value) for v in self.inputs):
            raise TypeError("Value.inputs needs a tuple of values.")
        object.__setattr__(self, "data", freeze(self.data))

    def with_text(self, text: str | None) -> Value:
        """Replace the text while keeping annotations, routes and context."""
        return replace(self, text=text)

    def with_data(self, **fields) -> Value:
        """Add or replace named fields without changing what another branch receives."""
        return replace(self, data={**self.data, **fields})

    def to(self, *ports: str) -> Value:
        """Emit this value on named outputs. An unqualified wire always receives it."""
        return replace(self, ports=tuple(dict.fromkeys(ports)))

    def map(self, function: Callable[[str], str | None]) -> Value:
        """Apply a function to present text. A returned None keeps the envelope."""
        return self if self.text is None else self.with_text(function(self.text))

    def bind(self, function: Callable):
        """Give the entire value to a function that can return zero, one or many arrivals."""
        return function(self)

    def history(self):
        """Visit each earlier binding once, newest first, including both sides of a join."""
        pending, seen = [self], set()
        while pending:
            item = pending.pop()
            if id(item) not in seen:
                seen.add(id(item))
                yield item
                pending.extend(reversed(item.inputs))


def values(result) -> tuple[Value, ...]:
    if result is None:
        return ()
    if isinstance(result, Value):
        return (result,)
    if isinstance(result, (list, tuple)) and all(isinstance(v, Value) for v in result):
        return tuple(result)
    raise TypeError("process(value) returns Value, a tuple of Values, or None.")
