"""What travels along a wire: a value, and the story of how it came to be."""
from __future__ import annotations

from collections.abc import Callable, Iterator, Mapping
from dataclasses import dataclass, field, replace
from typing import Any


@dataclass(frozen=True)
class Envelope:
    """A value with its history. It never changes: every step makes a new one and keeps the old.

    Most nodes never see one. `def shout(said)` gets what is inside, and what it returns is put in
    a new envelope. Ask for the envelope itself where it matters what came before:

        def pick(drafts: Envelope):
            drafts.value     what is inside
            drafts.source    the name of the node that made it
            drafts.took      how many seconds that node needed
            drafts.facts     what that node noted about it, such as {'model': 'claude-haiku-5-5'}
            drafts.came_from the envelopes it was made of
            drafts.parts     the envelopes inside, after `every(...)`
    """

    value: Any
    source: str = ''
    took: float = 0.0
    facts: Mapping[str, Any] = field(default_factory=dict)
    came_from: tuple[Envelope, ...] = ()
    parts: tuple[Envelope, ...] = ()
    order: tuple[int, ...] = ()  # Where it stood in what was said, however late it arrives.

    def map(self, change: Callable[[Any], Any]) -> Envelope:
        """The same envelope with something else inside."""
        return replace(self, value=change(self.value))

    def noting(self, **facts: Any) -> Envelope:
        """The same envelope with more facts on it, for the nodes that come after."""
        return replace(self, facts={**self.facts, **facts})

    def history(self) -> Iterator[Envelope]:
        """This envelope, then everything it was made of, back to what was said."""
        yield self
        for earlier in self.came_from:
            yield from earlier.history()

    def __str__(self) -> str:
        return str(self.value)


class Out:
    """More than one way out of a node. Only the outputs that are named get something.

        @node(out=('easy', 'hard'))
        def weigh(said):
            return Out(easy=said) if len(said) < 80 else Out(hard=said)

    One name is an "or": it goes this way or that way. Several names are an "and":
    `Out(easy=said, log=said)` gives each of them a copy.
    """

    def __init__(self, **values: Any):
        self.values = values

    def __repr__(self) -> str:
        return f'Out({", ".join(f"{name}={value!r}" for name, value in self.values.items())})'


def wrap(value: Any) -> Envelope:
    return value if isinstance(value, Envelope) else Envelope(value)


def unwrap(value: Any) -> Any:
    return value.value if isinstance(value, Envelope) else value
