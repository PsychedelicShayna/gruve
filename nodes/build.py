"""Turn a function that is written with nodes into a graph, by calling it once with wires.

    @node
    def process(transcript: str) -> None:
        transcript |> strip |> paste

Inside such a function a node does not run. It puts itself in the graph and gives back a wire. In any
other place it is the plain function that it was made from, so `strip(" a ")` is "a".
"""
from __future__ import annotations

from contextlib import contextmanager
from contextvars import ContextVar
from dataclasses import replace
from enum import Enum
import inspect
import sys

from . import types
from .graph import BACK, INTO, Box, Graph, Link, Param, Result, passed, spec_of
from .spec import INPUT, MISSING, Field, NodeProblem, Port, Spec, describe, humane, unwired

building: ContextVar = ContextVar("building", default=None)
lenient: ContextVar = ContextVar("lenient", default=False)
REGISTRY: dict[str, Spec] = {}   # Every built-in kind of node.
NODES: dict[str, "Node"] = {}    # The same, as they are called in the code.


@contextmanager
def loosely(on=True):
    """Open a graph for the editor even when a node in it is gone or has changed. A run never does this."""
    token = lenient.set(on)
    try:
        yield
    finally:
        lenient.reset(token)


class Wire:
    """What a node gives back inside a graph. `reply` is its first output, and `reply.conversation` another."""
    __slots__ = ("_box", "_port", "_outs")

    def __init__(self, box, port, outs=()):
        self._box, self._port, self._outs = box, port, outs

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        if name not in self._outs and not lenient.get():  # The editor shows such a wire as a problem.
            has = f"It has {', '.join(self._outs)}." if self._outs else "Nothing leaves it."
            raise NodeProblem(f"{self._box} has no output named {name}. {has}")
        return Wire(self._box, name, self._outs)

    def _refuse(self, *_):
        raise NodeProblem("A wire has no value while the graph is drawn. Use a node for this, such as `when` or `python`.")

    __bool__ = __iter__ = __len__ = __getitem__ = __add__ = __radd__ = __lt__ = __gt__ = __int__ = _refuse


class Builder:
    def __init__(self):
        self.boxes, self.specs, self.names = [], {}, {}

    def add(self, spec, args, keep, fields):
        fixed = len(spec.inputs)
        if lenient.get() and len(args) > fixed and not spec.several:
            args = ()  # Nobody can say which of them is gone. Empty sockets ask for their wires.
        if len(args) > fixed and not spec.several:
            raise NodeProblem(f"{spec.id} takes {fixed} input{'s' * (fixed != 1)}, and {len(args)} are given.")
        named = {port.name: index for index, port in enumerate(spec.inputs)}
        wires = [self.link(arg) for arg in args]
        wires += [None] * (fixed - len(wires))
        values, dynamic = {}, {}
        for key, value in fields.items():
            if key in named:  # An input may be named as well: append_user(conversation, text=said)
                wires[named[key]] = self.link(value)
            elif spec.field(key) is None and lenient.get():
                continue
            elif spec.field(key) is None:
                known = [*named, *(item.name for item in spec.fields)]
                raise NodeProblem(f"{spec.id} has no input or property named {key}. It has {', '.join(known) or 'none'}.")
            elif isinstance(value, Wire) or value is INPUT:
                dynamic[key] = None if value is INPUT else self.link(value)
            elif isinstance(value, Node):  # A node that is run by another one: for_each$(node=tidy)
                values[key], self.specs[value.spec.id] = value.spec.id, value.spec
            else:
                values[key] = types.text_of(value) if spec.field(key).kind == "type" else value
        keep = (keep,) if isinstance(keep, str) else tuple(keep)
        self.specs[spec.id] = spec
        ident = f"#{len(self.boxes)}"  # Counted here, because a plain value above became a box of its own.
        box = Box(ident, spec.id, tuple(wires), values, dynamic, keep)
        self.boxes.append(box)
        shape = Graph(params=(), boxes=(box,))
        inside = {socket.key for socket in shape.sockets(ident, self.specs)}
        if lenient.get() and not set(keep) <= inside:
            self.boxes[-1] = box = replace(box, keep=tuple(key for key in keep if key in inside))
            shape, keep = Graph(params=(), boxes=(box,)), box.keep
        if wrong := [key for key in keep if key not in inside]:
            raise NodeProblem(f"{spec.id} has no input named {wrong[0]} to keep. It has {', '.join(sorted(inside)) or 'none'}.")
        outs = tuple(out.key for out in shape.outputs(ident, self.specs))
        return Wire(ident, outs[0] if outs else "", outs)

    def link(self, value):
        if value is unwired:
            return None
        if isinstance(value, Wire):
            if not value._port:
                raise NodeProblem(f"Nothing leaves {self.boxes[int(value._box[1:])].type}, so it cannot be wired on.")
            return Link(value._box, value._port)
        # A plain value in the place of a wire is a value node.
        kind = "text" if isinstance(value, str) else "switch" if isinstance(value, bool) else \
            "number" if isinstance(value, (int, float)) else "data" if value is None or isinstance(value, (list, dict)) else ""
        if not kind:
            raise NodeProblem(f"{type(value).__name__} cannot go on a wire here. Use a node that makes it.")
        return self.link(self.add(REGISTRY[kind], (), (), {"value": value}))


class Node:
    """A kind of node, as it is called in the code."""

    def __init__(self, spec):
        self.spec = spec
        self.__name__, self.__doc__ = spec.id, spec.doc

    def __call__(self, *args, keep=(), **fields):
        builder = building.get()
        if builder is None:
            return self.spec.run(*args, **fields)
        return builder.add(self.spec, args, keep, fields)

    def __repr__(self):
        return f"<node {self.spec.id}: {self.spec.signature}>"


class Lost(Node):
    """A node of your own that is gone or broken. It has the sockets that the graph uses, and it never runs."""

    def __init__(self, name, reason, path):
        super().__init__(Spec(name, humane(name), "Mine", reason, outputs=(Port("result"),), noun=f"{name}_1", path=path, lost=reason))

    def __call__(self, *args, keep=(), **fields):
        builder = building.get()
        if builder is None:
            raise NodeProblem(self.spec.lost)
        known, keep = builder.specs.get(self.spec.id, self.spec), (keep,) if isinstance(keep, str) else tuple(keep)
        names = [port.name for port in known.inputs]
        names += [f"input_{n + 1}" for n in range(len(names), len(args))]
        if len(names) < 2 and (passed_on := [key for key in keep if key not in fields]):
            names = passed_on[:1]  # What is passed on is an input, so this is what the only one was called.
        inputs = tuple(Port(name, optional=True) for name in names)
        new = tuple(Field(key, "Any", None, "json") for key in fields if known.field(key) is None)
        wire = builder.add(replace(known, inputs=inputs, fields=known.fields + new), args, keep, fields)
        return LostWire(wire._box, wire._port, wire._outs, builder)


class LostWire(Wire):
    """Nobody knows what came out of a node that is gone, except by what was taken from it."""
    __slots__ = ("_builder",)

    def __init__(self, box, port, outs, builder):
        super().__init__(box, port, outs)
        self._builder = builder

    def __getattr__(self, name):
        if name.startswith("__"):
            raise AttributeError(name)
        kind = self._builder.boxes[int(self._box[1:])].type
        spec = self._builder.specs[kind]
        if name not in self._outs and name not in {port.name for port in spec.outputs}:
            self._builder.specs[kind] = replace(spec, outputs=(*spec.outputs, Port(name)))
        return LostWire(self._box, name, self._outs, self._builder)


class Outputs(dict):
    """`return outputs(clean=..., words=...)`: each becomes an output of the node."""


def outputs(**named):
    return Outputs(named)


class Flow(Node):
    """A node made of nodes."""

    def __init__(self, function, *, title=None, path=None, source=""):
        self.function = function
        self.graph, self.specs = draw(function)
        super().__init__(spec_of(self.graph, self.specs, title=title, path=path, source=source, flow=self))

    def __call__(self, *args, keep=(), **fields):
        if building.get() is not None:
            return super().__call__(*args, keep=keep, **fields)
        from .run import start
        given = dict(zip((p.name for p in self.graph.params if not p.setting), args), **fields)
        return start(self, given)


def draw(function):
    """Call the function with wires. Returns the graph and the kinds of node in it."""
    signature = inspect.signature(function)
    params, given, keywords = [], [], {}
    for item in signature.parameters.values():
        if item.kind in (item.VAR_POSITIONAL, item.VAR_KEYWORD):
            raise NodeProblem(f"{function.__name__}: write each input out. *{item.name} cannot be drawn.")
        setting = item.kind is item.KEYWORD_ONLY
        kind = "Any" if item.annotation is item.empty else types.text_of(item.annotation)
        params.append(Param(item.name, kind, MISSING if item.default is item.empty else item.default, setting))
        wire = Wire(INTO, item.name, (item.name,))
        if setting:
            keywords[item.name] = wire
        else:
            given.append(wire)
    builder, scope = Builder(), {}
    code = getattr(function, "__wrapped__", function).__code__

    def watch(frame, event, _):
        if event == "return" and frame.f_code is code:
            scope.update(frame.f_locals)

    token, before = building.set(builder), sys.getprofile()
    sys.setprofile(watch)
    try:
        back = function(*given, **keywords)
    finally:
        sys.setprofile(before)
        building.reset(token)
    results = None
    if back is not None:
        named = back if isinstance(back, Outputs) else {"result": back}
        results = []
        for name, value in named.items():
            results.append(Result(name, builder.link(value)))
    # A box is called what the variable is called that holds its result.
    names = {}
    for name, value in scope.items():
        if isinstance(value, Wire) and value._box != INTO and value._box not in names and not name.startswith("_"):
            names[value._box] = name
    taken = {*names.values(), *(p.name for p in params), INTO, BACK}
    for box in builder.boxes:
        if box.name not in names:
            base = builder.specs[box.type].noun
            names[box.name] = name = _next(base, taken)
            taken.add(name)
    move = lambda link: Link(names.get(link.box, link.box), link.port) if link else None
    boxes = tuple(replace(box, name=names[box.name], wires=tuple(map(move, box.wires)),
                          dynamic={key: move(link) for key, link in box.dynamic.items()}) for box in builder.boxes)
    doc = inspect.getdoc(function) or ""
    graph = Graph(function.__name__, doc, tuple(params), boxes,
                  None if results is None else tuple(replace(item, link=move(item.link)) for item in results))
    return graph, builder.specs


def _next(base, taken):
    name, index = base, 2
    while name in taken:
        name, index = f"{base}_{index}", index + 1
    return name


def node(function):
    """Make a node of a function that is written with nodes."""
    return Flow(function)


def primitive(group, title=None, **options):
    """Make a node of a plain function. Its first line says what goes in and what comes out."""
    def wrap(function):
        spec = describe(function, title=title, group=group, **options)
        REGISTRY[spec.id] = spec
        NODES[spec.id] = made = Node(spec)
        return made
    return wrap


__all__ = ["Builder", "Enum", "Flow", "NODES", "Node", "REGISTRY", "Wire", "building", "node", "outputs", "passed", "primitive"]
