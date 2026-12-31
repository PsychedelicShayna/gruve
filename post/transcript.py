"""What flows along the wires of a graph: the transcript, and what nodes make of it."""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field, fields, replace
from math import isfinite
from types import MappingProxyType
from typing import dataclass_transform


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
    """What a node receives and what it returns.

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


@dataclass_transform(kw_only_default=True)
class Outputs:
    """Several named outputs for one node. Subclass it and name each output as a field.

        class Routes(Outputs):
            roleplay: Transcript | None = None
            other: Transcript | None = None

        def process(said: Transcript) -> Routes:
            return Routes(roleplay=said) if ... else Routes(other=said)

    Each field is one output dot on the node. Connect a wire to it with node_name["roleplay"].
    A field left as None sends nothing down its wire. A field may also hold a list of
    Transcripts, which arrive one after another.
    """

    def __init_subclass__(cls, **options):
        super().__init_subclass__(**options)
        dataclass(cls, kw_only=True)


def values(result) -> tuple[Transcript, ...]:
    """What a node's return value puts on its wires."""
    if result is None:
        return ()
    if isinstance(result, Transcript):
        return (result,)
    if isinstance(result, (list, tuple)) and all(isinstance(v, Transcript) for v in result):
        return tuple(result)
    if isinstance(result, Outputs):
        sent = []
        for item in fields(result):
            for value in values(getattr(result, item.name)):
                sent.append(replace(value, ports=(item.name,)))
        return tuple(sent)
    raise NodeError(f"process returned {type(result).__name__}. Return a Transcript, None, a list of Transcripts "
                    "or an Outputs class. To return text, write said.with_text(text).")


class NodeError(ValueError):
    """A mistake in how a node is written. Its message says what to write and holds none of your text."""
