"""The editable subset of a post-processor is ordinary Python with named bindings."""
from __future__ import annotations

from dataclasses import dataclass, replace
from graphlib import CycleError, TopologicalSorter
import keyword
from pathlib import Path
import re
import sys

from ..shape.filters.stages import is_graph
from .transcript import Transcript

MODES = ("each", "serial", "first", "race", "all")
RESERVED = {"source", "node", "paste", "graph", "run", "process", "__name__", "__file__"}


@dataclass(frozen=True)
class Wire:
    name: str
    port: str = ""

    def code(self):
        return self.name + (f"[{self.port!r}]" if self.port else "")


@dataclass(frozen=True)
class Box:
    name: str
    kind: str
    path: str = ""
    wires: tuple[Wire, ...] = ()
    when: str = "each"

    def code(self):
        args = [repr(self.path)] if self.kind == "node" else []
        args.extend(wire.code() for wire in self.wires)
        if self.when != "each":
            args.append(f"when={self.when!r}")
        return f"{self.name} = {self.kind}({', '.join(args)})"


@dataclass(frozen=True)
class Diagram:
    boxes: tuple[Box, ...]
    outputs: tuple[str, ...]

    @property
    def names(self):
        return {b.name: b for b in self.boxes}

    def validate(self, *, runnable=False):
        names = self.names
        if len(names) != len(self.boxes) or len(names) > 256:
            raise ValueError("Use distinct names and at most 256 nodes.")
        if sum(b.kind == "source" for b in self.boxes) != 1:
            raise ValueError("A graph needs one source.")
        for b in self.boxes:
            if not b.name.isidentifier() or keyword.iskeyword(b.name) or b.name in RESERVED:
                raise ValueError(f"Choose a different Python name for {b.name!r}.")
            if b.when not in MODES or b.kind not in ("source", "node", "paste"):
                raise ValueError(f"Unknown operation on {b.name}.")
            if b.kind == "source" and (b.wires or b.when != "each"):
                raise ValueError("The source takes no inputs.")
            if (b.kind == "node") != bool(b.path):
                raise ValueError(f"Check the file on {b.name}.")
            if len(set(b.wires)) != len(b.wires):
                raise ValueError(f"That wire already goes into {b.name}.")
            for wire in b.wires:
                if wire.name not in names:
                    raise ValueError(f"Unknown input {wire.name!r}.")
            if runnable and b.kind != "source" and not b.wires:
                raise ValueError(f"Connect an input to {b.name} or remove it.")
        if len(set(self.outputs)) != len(self.outputs) or not set(self.outputs) <= names.keys():
            raise ValueError("Choose distinct outputs from this graph.")
        self.ordered()
        return self

    def ordered(self):
        indices = {b.name: i for i, b in enumerate(self.boxes)}
        if all(indices[w.name] < indices[b.name] for b in self.boxes for w in b.wires):
            return self.boxes
        try:
            order = TopologicalSorter({b.name: tuple(w.name for w in b.wires) for b in self.boxes}).static_order()
            by_name = self.names
            return tuple(by_name[key] for key in order)
        except CycleError:
            raise ValueError("That wire would feed a result back into itself.") from None

    @property
    def returns(self):
        """Without explicit exports every branch runs. Surface its loose ends to Python callers."""
        if self.outputs:
            return self.outputs
        connected = {wire.name for b in self.boxes for wire in b.wires}
        return tuple(b.name for b in self.ordered() if b.name not in connected)

    def needed(self):
        if not self.outputs:
            return set(self.names)
        live = set(self.outputs)
        for b in reversed(self.ordered()):
            if b.name in live:
                live.update(w.name for w in b.wires)
        return live

    def consumers(self, name):
        return [b for b in self.boxes if any(w.name == name for w in b.wires)]

    def change(self, box):
        return Diagram(tuple(box if b.name == box.name else b for b in self.boxes), self.outputs).validate()

    def with_wires(self, target, wires):
        previous = self.names[target]
        result = self.change(replace(previous, wires=tuple(wires)))
        if not self.outputs:
            return result
        # Extending a leaf moves the return to its successor. Existing branches
        # that have another consumer can also be explicitly marked as outputs.
        ends = list(self.outputs)
        for wire in wires:
            if wire not in previous.wires and wire.name in ends and not self.consumers(wire.name):
                ends.remove(wire.name)
        for wire in previous.wires:
            if not result.consumers(wire.name) and wire.name not in ends:
                ends.append(wire.name)
        return replace(result, outputs=tuple(ends))

    def add(self, path="", origin=None, *, kind="node"):
        file = Path(path)  # Every graph has the same filename, so its folder names the node.
        filename = re.sub(r"^\d+[-_]", "", file.parent.name if is_graph(file) else file.name)
        base = re.sub(r"[^a-zA-Z0-9_]", "_", filename.split(".")[0]) or "deliver"
        if not base.isidentifier() or keyword.iskeyword(base) or base in RESERVED:
            base = "use_" + base
        name, index = base, 2
        while name in self.names:
            name, index = f"{base}_{index}", index + 1
        outputs = (*self.outputs, name) if self.outputs else ()
        made = Diagram((*self.boxes, Box(name, kind, path)), outputs).validate()
        if origin:
            made = made.with_wires(name, (Wire(origin),))
        return made, name

    def remove(self, name):
        if self.names[name].kind == "source":
            raise ValueError("The input belongs to the graph.")
        boxes = tuple(replace(b, wires=tuple(w for w in b.wires if w.name != name))
                      for b in self.boxes if b.name != name)
        result = Diagram(boxes, tuple(n for n in self.outputs if n != name))
        if not self.outputs:
            return result.validate()
        parents = [w.name for w in self.names[name].wires if not result.consumers(w.name)]
        return replace(result, outputs=tuple(dict.fromkeys((*result.outputs, *parents)))).validate()

    def rename(self, old, new):
        boxes = tuple(replace(b, name=new if b.name == old else b.name,
                              wires=tuple(Wire(new if w.name == old else w.name, w.port) for w in b.wires))
                      for b in self.boxes)
        return Diagram(boxes, tuple(new if out == old else out for out in self.outputs)).validate()


@dataclass(frozen=True, eq=False)
class Expression:
    kind: str
    path: str = ""
    inputs: tuple = ()
    when: str = "each"

    def __call__(self, *inputs: Expression | Outlet, when: str | None = None) -> Expression:
        """Wire a node that has no wires yet: `node("x.py")(said)` is `node("x.py", said)`.

        The wire comes last, so a node with its file given is a step that takes the value.
        """
        if self.kind != "node" or self.inputs or not inputs:
            raise TypeError('Only a node without wires takes them this way: node("file.py")(said).')
        return Expression("node", self.path, inputs, self.when if when is None else when)

    def __getitem__(self, port: str):
        """Select an output by name, as in annotated['question']."""
        if not isinstance(port, str) or not port:
            raise ValueError("Give the port a name.")
        return Outlet(self, port)


@dataclass(frozen=True)
class Outlet:
    expression: Expression
    port: str


def source() -> Expression:
    """Bind the original Transcript exactly once. Reuse it on as many wires as you like."""
    return Expression("source")


def node(path: str, *inputs: Expression | Outlet, when: str = "each") -> Expression:
    """Call a Python file or another graph. Paths are relative to this file.

    `node("x.py", said)` and `node("x.py")(said)` are the same edge.
    """
    return Expression("node", path, inputs, when)


def paste(*inputs: Expression | Outlet, when: str = "each") -> Expression:
    """Queue one ordered paste and pass the value on. History and Studio hold the request."""
    return Expression("paste", inputs=inputs, when=when)


def bind(scope, outputs):
    """Use the same rules for an imported module and the editor's non-executing reader."""
    pairs = [(key, v) for key, v in scope.items() if isinstance(v, Expression)]
    names = {v: key for key, v in pairs}
    if len(names) != len(pairs):
        raise ValueError("Give each call one distinct binding.")

    def wire(ref):
        if isinstance(ref, Outlet):
            return Wire(names[ref.expression], ref.port)
        return Wire(names[ref])

    try:
        boxes = tuple(Box(key, e.kind, e.path, tuple(map(wire, e.inputs)), e.when) for key, e in pairs)
        return Diagram(boxes, tuple(names[out] for out in outputs)).validate()
    except (TypeError, KeyError):
        raise ValueError("Assign each call to a name before wiring it.") from None


@dataclass(frozen=True)
class Graph:
    path: Path
    diagram: Diagram

    async def __call__(self, value: Transcript):
        """A composed function is itself callable. Return its values, keeping delivery with the caller."""
        from .runtime import Runtime
        return (await Runtime(self.path.parent).evaluate(self, value)).values


def graph(*outputs: Expression) -> Graph:
    """Run every branch. Passing names restricts execution to those exports and their inputs."""
    frame = sys._getframe(1)
    return Graph(Path(frame.f_globals["__file__"]).resolve(), bind(frame.f_locals, outputs))
