"""Nodes, and the edges between them, written as ordinary Python.

A node is a function that takes an envelope. A graph is a tuple of names bound with `:=`:

    (
        words := heard | tidy,
        quick := words | rewrite(Model("anthropic/claude-haiku-5-5")),
        final := race(quick, words | rewrite(Model("openai/gpt-6-luna"))) | paste,
    )

`heard` is not text here. It is the edge that speech arrives on, and `edge | node` does not call the
node: it notes that the node is fed by that edge and gives back the edge that leaves the node. So
running the tuple once draws the graph, and using a name twice is an edge that forks. Each place a
node is used remembers where in the source it was written, so the editor can change that text.
"""
from collections import namedtuple
import inspect
import sys

from .envelope import Envelope, lift

GATES = {
    'each': 'Run once for every envelope that arrives, side by side.',
    'queue': 'Run once for every envelope that arrives, one after the other.',
    'first': 'Run for the first envelope. Later ones are ignored, their work goes on.',
    'race': 'Run for the first envelope and cancel the work behind the others.',
    'prefer': 'Run for the first edge in the list that brings something.',
    'gather': 'Wait for every edge, then run once with all of them as parts.',
}
ONCE = {'first', 'race', 'prefer', 'gather'}  # These gates let the node run one time only.

Where = namedtuple('Where', 'file line column end_line end_column')


class NotANode(TypeError):
    pass


class Node:
    """A function with the one signature, and the arguments already chosen for it.

    Calling it with an envelope runs it. Calling it with an edge wires it. Calling it with anything
    else chooses arguments and gives a new node, so `replace("teh", "the")` is a node.
    """

    def __init__(self, fn, *, name=None, args=(), kwargs=None, outputs=(), kind='python', origin=None):
        self.fn = fn
        self.name = name or getattr(fn, '__name__', 'node')
        self.args = tuple(args)
        self.kwargs = dict(kwargs or {})
        self._outputs = outputs  # Names, or a function of the chosen arguments that gives them.
        self.kind = kind        # Only for the color of the node: python, text, model, decide, effect, graph.
        self.origin = origin    # (path, line) of the definition, for "go to definition".
        self.__doc__ = inspect.getdoc(fn)
        self.takes_text = _takes_text(fn)

    @property
    def outputs(self):
        if callable(self._outputs):
            try:
                return tuple(self._outputs(*self.args, **self.kwargs))
            except TypeError:
                return ()
        return tuple(self._outputs)

    def configured(self, *args, **kwargs):
        return type(self)._copy(self, args=self.args + args, kwargs={**self.kwargs, **kwargs})

    @classmethod
    def _copy(cls, node, **changes):
        new = object.__new__(cls)
        new.__dict__.update(node.__dict__)
        new.__dict__.update(changes)
        return new

    def __call__(self, *args, **kwargs):
        first = args[0] if args else None
        if isinstance(first, (Edge, Meeting)) or _edges(first):
            node = self.configured(*args[1:], **kwargs) if len(args) > 1 or kwargs else self
            return _place(first, node)
        if isinstance(first, Envelope):
            node = self.configured(*args[1:], **kwargs) if len(args) > 1 or kwargs else self
            return node.run(first)
        return self.configured(*args, **kwargs)

    def __ror__(self, left):
        if _edges(left):
            return _place(left, self)
        return NotImplemented

    def run(self, envelope):
        """One envelope in, one out. Not run for a Nothing."""
        if not envelope.is_just:
            return envelope
        given = envelope.text if self.takes_text else envelope
        return lift(self.fn(given, *self.args, **self.kwargs), envelope)

    @property
    def signature(self):
        """How the node is written when it is used: its name and the arguments it can take."""
        try:
            parameters = list(inspect.signature(self.fn).parameters.values())[1:]
        except (TypeError, ValueError):
            return self.name
        written = [str(p) if len(str(p)) <= 30 else f'{p.name}=…' for p in parameters]
        return f'{self.name}({", ".join(written)})' if parameters else self.name

    @property
    def shape(self):
        """What goes in and what comes out, for the face of the node."""
        end = ' | '.join(self.outputs) if self.outputs else ('text' if self.takes_text else 'envelope')
        return f'{"text" if self.takes_text else "envelope"} → {end}'

    def __repr__(self):
        chosen = [repr(a) for a in self.args] + [f'{k}={v!r}' for k, v in self.kwargs.items()]
        return f'{self.name}({", ".join(chosen)})' if chosen else self.name


def _takes_text(fn):
    """A first parameter named `text` or annotated `str` gets the text, and its text result is put back
    into the envelope. Any other first parameter gets the envelope itself."""
    try:
        parameters = list(inspect.signature(fn).parameters.values())
    except (TypeError, ValueError):
        return False
    return bool(parameters) and (parameters[0].name == 'text' or parameters[0].annotation in (str, 'str'))


def node(fn=None, *, outputs=(), kind=None):
    """Make a function a node. Top-level functions of a file in a post-processor folder already are."""
    def wrap(target):
        made = target if isinstance(target, Node) else Node(target)
        changes = {key: value for key, value in (('_outputs', outputs), ('kind', kind)) if value}
        return Node._copy(made, **changes) if changes else made
    return wrap if fn is None else wrap(fn)


def outputs(*names):
    """Give a node named outputs. It picks them with `envelope.to("name")`: one, or several for copies."""
    return node(outputs=names)


_wrapped = {}


def as_node(target):
    if isinstance(target, Node):
        return target
    if isinstance(target, (Edge, Meeting, Envelope)) or not callable(target):
        raise NotANode(f'{_describe(target)} is not a node. After | comes a function that takes an envelope.')
    if target not in _wrapped:
        _wrapped[target] = Node(target)
    return _wrapped[target]


def _describe(value):
    return 'an edge' if isinstance(value, (Edge, Meeting)) else repr(value)


class Edge:
    """Where the envelopes of one node leave. `edge.name` is one named output of that node."""
    __slots__ = ('board', 'placed', 'output')

    def __init__(self, board, placed, output=None):
        self.board, self.placed, self.output = board, placed, output

    def __or__(self, target):
        return _place(self, target)

    def __getattr__(self, name):
        if name.startswith('__'):
            raise AttributeError(name)
        known = self.placed.node.outputs if self.placed else ()
        if self.output is None and name in known:
            return Edge(self.board, self.placed, name)
        source = self.placed.node.name if self.placed else 'heard'
        raise AttributeError(f'{source} has no output named {name!r}'
                             + (f'. It has: {", ".join(known)}' if known else '. It has one output only.'))

    def __repr__(self):
        source = self.placed.name or self.placed.node.name if self.placed else 'heard'
        return f'<edge from {source}{"." + self.output if self.output else ""}>'


class Meeting:
    """Several edges into one node, and the gate that says what the node does as they arrive."""
    __slots__ = ('edges', 'gate')

    def __init__(self, edges, gate):
        self.edges, self.gate = tuple(edges), gate

    def __or__(self, target):
        return _place(self, target)


def _edges(value):
    return isinstance(value, (tuple, list)) and bool(value) and all(isinstance(v, Edge) for v in value)


def _gate(name):
    def meet(*edges):
        if len(edges) == 1 and _edges(edges[0]):
            edges = tuple(edges[0])
        if not edges or not all(isinstance(edge, Edge) for edge in edges):
            raise TypeError(f'{name}(…) takes edges, such as the names bound in the graph')
        return Meeting(edges, name)
    meet.__name__ = name
    meet.__doc__ = GATES[name]
    return meet


each, queue, first, race, prefer, gather = map(_gate, GATES)


class Placed:
    """One use of a node in a graph: what feeds it, through which gate, and where that was written."""
    __slots__ = ('node', 'inputs', 'gate', 'where', 'name', 'text')

    def __init__(self, node, inputs, gate, where):
        self.node, self.inputs, self.gate, self.where = node, inputs, gate, where
        self.name = None  # What it is bound to with := in the source.
        self.text = None  # The node as it is written there, such as replace("teh", "the").

    def __repr__(self):
        return f'<{self.name or "?"} := {self.node!r}>'


class Board:
    """The graph while its source runs. Every `edge | node` adds one placed node."""

    def __init__(self):
        self.placed = []
        self.heard = Edge(self, None)
        self.unwired = Edge(self, None)  # Brings nothing. A node fed by it waits to be wired.


def _place(feed, target):
    target = as_node(target)
    if isinstance(feed, Edge):
        edges, gate = (feed,), 'each'
    elif isinstance(feed, Meeting):
        edges, gate = feed.edges, feed.gate
    else:
        edges, gate = tuple(feed), 'each'
    board = edges[0].board
    if any(edge.board is not board for edge in edges):
        raise ValueError('these edges belong to different graphs')
    edges = tuple(edge for edge in edges if edge is not board.unwired)
    placed = Placed(target, edges, gate, _written_where())
    board.placed.append(placed)
    return Edge(board, placed)


def _written_where():
    """The source position of the `edge | node` or `node(edge)` that is running in the caller's code."""
    frame = sys._getframe(1)
    while frame is not None and frame.f_code.co_filename == __file__:
        frame = frame.f_back
    if frame is None:
        return None
    code = frame.f_code
    try:
        line, end_line, column, end_column = list(code.co_positions())[frame.f_lasti // 2]
    except IndexError:
        return None
    if None in (line, end_line, column, end_column):
        return None
    return Where(code.co_filename, line, column, end_line, end_column)


class Graph(Node):
    """Placed nodes and their edges. A graph is a node too: an envelope goes in at `heard`, and what
    its last node gives comes out, so a graph can be placed in another graph."""

    def __init__(self, name, placed, result=None, doc=None, origin=None):
        super().__init__(self._run_inside, name=name, kind='graph', origin=origin)
        self.placed = list(placed)
        self.result = result  # The placed node whose output leaves the graph, or None.
        self.__doc__ = doc
        self.takes_text = False

    def _run_inside(self, envelope):
        from .running import run_inside
        return run_inside(self, envelope)

    def feeds(self, placed):
        """(consumer, index of its input) for every edge that leaves `placed`. None: from `heard`."""
        return [(other, i) for other in self.placed
                for i, edge in enumerate(other.inputs) if edge.placed is placed]


def graph_from(board, name, last=None, doc=None, origin=None, in_scope=()):
    """Finish a board: name what was not named, and say which node gives the result.

    A name made up here is none of `in_scope`, so writing it into the source hides no node.
    """
    taken = {'heard', 'unwired'}
    for placed in board.placed:
        if placed.name in taken:
            placed.name = None
        if placed.name:
            taken.add(placed.name)
    taken.update(in_scope)
    for placed in board.placed:
        if not placed.name:
            placed.name = unused_name(placed.node.name, taken)
            taken.add(placed.name)
    result = last.placed if isinstance(last, Edge) and last.placed in board.placed else None
    return Graph(name, board.placed, result, doc, origin)


def unused_name(wanted, taken):
    """`wanted` as a Python name, with _1, _2 … behind it until it is none of `taken`."""
    wanted = ''.join(c if c.isalnum() or c == '_' else '_' for c in wanted) or 'node'
    if wanted[0].isdigit():
        wanted = '_' + wanted
    name, count = wanted, 0
    while name in taken:
        count += 1
        name = f'{wanted}_{count}'
    return name


def graph(fn):
    """A function `heard -> tuple` as a graph. A compiled post-processor is written this way."""
    board = Board()
    made = fn(board.heard)
    last = made[-1] if isinstance(made, (tuple, list)) and made else made
    from .naming import name_from_source
    name_from_source(board.placed)
    return graph_from(board, fn.__name__, last, inspect.getdoc(fn))
