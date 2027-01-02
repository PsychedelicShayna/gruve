"""What travels along an edge: text with what is known about it, or nothing.

An envelope is never changed. A node that wants different text makes a new envelope from the one it
got. `Just("words")` carries text, `Nothing("why")` carries none, and a node after a Nothing is not
run. That makes every node the same shape, envelope in and envelope out, including the nodes that
paste, speak or only decide.
"""
from dataclasses import dataclass, field, replace

_KEEP = object()


@dataclass(frozen=True, slots=True, repr=False)
class Envelope:
    text: str | None = None
    data: dict = field(default_factory=dict)  # Anything else a node wants the next one to know.
    trail: tuple = ()   # The names of the nodes it came through, oldest first.
    route: tuple = ()   # The outputs the node that made it sent it to. Empty: its only output.
    parts: tuple = ()   # What a gather received, one envelope for each edge.
    why: str = ''       # For a Nothing: the reason, shown where the graph stopped.
    failed: bool = False
    took: float = 0.0   # Seconds the node that made it worked.

    @property
    def is_just(self):
        return self.text is not None

    def __bool__(self):
        return self.is_just

    @property
    def origin(self):
        """The node that made this envelope. `heard` for what came from speech."""
        return self.trail[-1] if self.trail else 'heard'

    def __getitem__(self, key):
        return self.data[key]

    def get(self, key, default=None):
        return self.data.get(key, default)

    def with_(self, text=_KEEP, **data):
        """The same envelope with other text or more data."""
        if not self.is_just:
            return self
        return replace(self, text=self.text if text is _KEEP else text, data={**self.data, **data}, route=())

    def map(self, change):
        """Apply text -> text inside the envelope. A Nothing stays as it is."""
        return self.with_(change(self.text)) if self.is_just else self

    def bind(self, node):
        """Give the envelope to envelope -> envelope. A Nothing stays as it is."""
        return lift(node(self), self) if self.is_just else self

    def to(self, *outputs):
        """Send it out of the named outputs of the node. Several names: each gets a copy."""
        return replace(self, route=tuple(outputs)) if self.is_just else self

    def __or__(self, node):
        # The same pipe as on an edge, on a value: Just("um hi") | tidy runs tidy now.
        from .wiring import as_node
        return as_node(node)(self) if self.is_just else self

    def __repr__(self):
        if not self.is_just:
            return f'Nothing({self.why!r})' if self.why else 'Nothing'
        extra = ''.join(f', {key}={value!r}' for key, value in self.data.items())
        return f'Just({self.text!r}{extra})'


def Just(text, **data):
    """An envelope with text, and any named values the next node should know."""
    if not isinstance(text, str):
        raise TypeError(f'Just needs text, not {type(text).__name__}')
    return Envelope(text, data)


class _Nothing(Envelope):
    """`Nothing` is an envelope already. `Nothing("why")` gives one with a reason."""
    __slots__ = ()

    def __call__(self, why=''):
        return Envelope(None, why=str(why))


Nothing = _Nothing()


def lift(result, received):
    """What a node returned, as an envelope: text replaces the text, None means nothing goes on."""
    if isinstance(result, Envelope):
        return result
    if isinstance(result, str):
        return received.with_(result)
    if result is None:
        return Envelope(None, why='returned nothing')
    raise TypeError(f'a node returns an envelope, text or None, not {type(result).__name__}')
