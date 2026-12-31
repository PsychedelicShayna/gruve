"""A graph as Coconut, and Coconut as a graph. One format for a post-processor and for every node made of nodes.

    @node
    def process(transcript: str) -> None:
        history = load_json(file="conversation.json", type=list[dict[str, str]])
        asked = (history, transcript) |*> append_user
        asked |> save_json$(file="conversation.json")

`x |> f` puts one wire into f. `(x, y) |*> f` puts one wire into each input. `f$(a=1)` sets a property,
and `f$(a=x)` reads it from a wire. `x |?> f` runs f only when there is something in x.
A node of your own with several inputs or outputs is written with their names, `f(a=x, b=y).out`.
It can change while this graph is closed, and a name still finds the right one, or says that it is gone.
Where an input or a result has the name of a node, that node is written as `nodes.text`.
"""
from __future__ import annotations

import ast
from enum import Enum
import hashlib
import json
import re

from . import types
from .graph import BACK, INTO, Graph, resolve
from .spec import INPUT, MISSING, NodeProblem

HEAD = "from gruve.nodes import *"
MINE = "from gruve.nodes.mine import "
WIDTH = 100


# Writing -----------------------------------------------------------------------------------------


def value_code(value, kind="") -> str:
    """A property's value as it is written. A type is written as a type, a choice by its name."""
    if value is INPUT:
        return "INPUT"
    if kind == "type":
        return str(value)
    if isinstance(value, Enum):
        return f"{type(value).__name__}.{value.name}"
    if isinstance(value, str):
        if "\n" in value.strip("\n") and '"""' not in value and "\\" not in value and not value.endswith('"') and "\r" not in value:
            return f'"""{value}"""'
        return json.dumps(value, ensure_ascii=False).replace("\x7f", "\\x7f")
    if isinstance(value, (list, tuple)):
        inner = ", ".join(value_code(item) for item in value)
        return f"[{inner}]" if isinstance(value, list) else f"({inner}{',' * (len(value) == 1)})"
    if isinstance(value, dict):
        return "{" + ", ".join(f"{value_code(k)}: {value_code(v)}" for k, v in value.items()) + "}"
    return repr(value)


class Writer:
    def __init__(self, graph, specs):
        self.graph, self.specs = graph, specs
        self.typing = resolve(graph, specs)
        self.order = graph.ordered()
        self.uses = {}
        for link, target, key in graph.links():
            self.uses.setdefault(link.box, []).append((link, target, key))
        self.names = {*(item.name for item in graph.params), *(box.name for box in graph.boxes)}

    def kind(self, name):
        """A node as it is called. An input named `text` would otherwise hide the node with that name."""
        return f"nodes.{name}" if name in self.names else name

    def own(self, box):
        """Whether this is a node of your own whose sockets are known. Of one that is lost, only their order is."""
        spec = self.specs[box.type]
        return spec.path is not None and bool(spec.source)

    def named(self, box):
        """Whether its wires are written by name. Those of a repeated input have none, so then all stand in order."""
        spec = self.specs[box.type]
        return self.own(box) and len(spec.inputs) > 1 and spec.several is None

    def plain(self, link):
        """Whether a result can be written without the name of the output it comes from."""
        box, first = self.graph.names[link.box], self.graph.outputs(link.box, self.specs)[0]
        return first.key == link.port and not first.kept and not (self.own(box) and len(self.specs[box.type].outputs) > 1)

    def link(self, link):
        if link is None:
            return "unwired"
        if link.box == INTO:
            return link.port
        return link.box if self.plain(link) else f"{link.box}.{link.port}"

    def settings(self, box):
        spec, parts = self.specs[box.type], []
        for item in spec.fields:
            if item.name in box.dynamic:
                link = box.dynamic[item.name]
                parts.append(f"{item.name}={self.link(link) if link else 'INPUT'}")
            elif item.name in box.values:
                value = box.values[item.name]
                parts.append(f"{item.name}={self.kind(value) if item.kind == 'node' and value in self.specs else value_code(value, item.kind)}")
        if box.keep:
            parts.append(f'keep={value_code(box.keep[0] if len(box.keep) == 1 else box.keep)}')
        return ", ".join(parts)

    def given(self, box):
        """The inputs that are written. Empty ones at the end are left out, unless their number says something."""
        wires = list(box.wires)
        if not self.specs[box.type].several:
            while wires and wires[-1] is None:
                wires.pop()
        return wires

    def inline(self, box):
        """Whether this box can stand in the pipe of the node that uses it, without a name."""
        uses = self.uses.get(box.name, ())
        if len(uses) != 1 or uses[0][1] == BACK or uses[0][2] != 0:
            return None
        target = self.graph.names[uses[0][1]]
        return target if len(self.given(target)) == 1 and not self.named(target) and self.plain(uses[0][0]) else None

    def steps(self, box, silent):
        """The parts of the pipe that ends in this box."""
        spec, wires, settings = self.specs[box.type], self.given(box), self.settings(box)
        if self.named(box):
            parts = [f"{port.name}={self.link(link)}" for port, link in zip(spec.inputs, wires) if link]
            return [f"{self.kind(box.type)}({', '.join([*parts, *([settings] if settings else [])])})"]
        if not wires:
            return [f"{self.kind(box.type)}({settings})"]
        call = f"{self.kind(box.type)}$({settings})" if settings else self.kind(box.type)
        if len(wires) == 1:
            link = wires[0]
            source = self.graph.names.get(link.box) if link else None
            before = self.steps(source, silent) if source and source.name in silent and self.inline(source) == box else [self.link(link)]
            key = spec.inputs[0].name if spec.inputs else f"{spec.several.name}_1"
            return [*before, ("|?> " if (box.name, key) in self.typing.maybe else "|> ") + call]
        return [f"({', '.join(map(self.link, wires))})", "|*> " + call]

    def body(self, silent):
        lines, order = [], []

        def visit(box):
            wires = self.given(box)
            if len(wires) == 1 and wires[0]:
                source = self.graph.names.get(wires[0].box)
                if source and source.name in silent and self.inline(source) == box:
                    visit(source)
            order.append(box.name)

        for box in self.order:
            if box.name in silent and self.inline(box):
                continue
            steps = self.steps(box, silent)
            head = "" if box.name in silent else f"{box.name} = "
            text = head + " ".join(steps)
            if len(text) > WIDTH and len(steps) > 2 and "\n" not in text:
                text = f"{head}(\n        " + "\n        ".join(steps) + "\n    )"
            lines.append("    " + text)
            visit(box)
        return lines, order

    def acts(self, box):
        """Whether this box may do something that is seen outside: it ends here, or it runs other nodes."""
        spec = self.specs[box.type]
        return not spec.outputs or spec.path is not None or spec.flow is not None or any(item.kind == "node" for item in spec.fields)

    def nameless(self):
        """Boxes that need no name in the code, because reading it back gives them the same one.

        A box without a name stands in the pipe of the box that uses it, which can be further down. What
        a graph does is done in the order it is written, so a box that acts never moves past another one.
        """
        acting = [box.name for box in self.order if self.acts(box)]
        silent = {box.name for box in self.order
                  if re.sub(r"_\d+$", "", box.name) == re.sub(r"_\d+$", "", self.specs[box.type].noun)
                  and (not self.uses.get(box.name) or self.inline(box))}
        while True:
            _, order = self.body(silent)
            written = [name for name in order if name in set(acting)]
            if moved := next((name for name, now in zip(acting, written) if name != now), None):
                silent = silent - {moved}
                continue
            taken = {INTO, BACK, *(p.name for p in self.graph.params), *(name for name in order if name not in silent)}
            for name in order:
                if name in silent:
                    given = self.specs[self.graph.names[name].type].noun
                    base, index = given, 2
                    while given in taken:
                        given, index = f"{base}_{index}", index + 1
                    if given != name:
                        silent = silent - {name}
                        break
                    taken.add(given)
            else:
                return silent

    def head(self):
        parts, star = [], False
        for item in sorted(self.graph.params, key=lambda p: p.setting):
            if item.setting and not star:
                parts.append("*")
                star = True
            default = "" if item.default is MISSING else f" = {value_code(item.default)}"
            parts.append(f"{item.name}: {item.type}{default}")
        if self.graph.results is None:
            back = "None"
        else:
            back = "{" + ", ".join(f'"{r.name}": {self.typing.takes.get((BACK, r.name), "Any")}' for r in self.graph.results) + "}"
        return f"def {self.graph.name}({', '.join(parts)}) -> {back}:"

    def write(self):
        lines, _ = self.body(self.nameless())
        doc = self.graph.doc.strip()
        if doc:
            quoted = doc.replace("\\", "\\\\").replace('"""', '\\"""')
            lines.insert(0, '    """' + quoted.replace("\n", "\n    ") + '"""')
        if self.graph.results is not None:
            lines.append("    return outputs(" + ", ".join(f"{r.name}={self.link(r.link)}" for r in self.graph.results) + ")")
        if len(lines) == bool(doc):
            lines.append("    pass")
        mine = sorted(kind for kind in self.graph.kinds(self.specs) if kind in self.specs and self.specs[kind].path is not None)
        imports = HEAD + "\n" + (MINE + ", ".join(mine) + "\n" if mine else "")
        return f"{imports}\n\n@node\n{self.head()}\n" + "\n".join(lines) + "\n"


def write(graph: Graph, specs) -> str:
    return Writer(graph, specs).write()


# Reading -----------------------------------------------------------------------------------------


ALLOWED = (ast.Module, ast.FunctionDef, ast.arguments, ast.arg, ast.Assign, ast.Expr, ast.Return, ast.Pass, ast.Call, ast.keyword,
           ast.Name, ast.Attribute, ast.Constant, ast.Tuple, ast.List, ast.Dict, ast.Starred, ast.Subscript, ast.BinOp, ast.BitOr,
           ast.UnaryOp, ast.USub, ast.Load, ast.Store, ast.ImportFrom, ast.alias, ast.IfExp, ast.Compare, ast.Is, ast.NamedExpr,
           ast.Lambda)  # Older versions of Coconut write `|?>` as a lambda that checks for None.


def check(python: str):
    """Refuse everything but node calls, so that a graph can be drawn without running what else a file does."""
    marks = {number: int(found[1]) for number, line in enumerate(python.splitlines(), 1)
             if (found := re.search(r"#(\d+) \(line in Coconut source\)", line))}
    tree = ast.parse(python.partition('\nif __name__ == "__main__":')[0])  # The compiler wrote what follows.
    for item in ast.walk(tree):
        fine = isinstance(item, ALLOWED)
        if isinstance(item, ast.ImportFrom):
            fine = item.module in ("gruve.nodes", "gruve.nodes.mine", "gruve.nodes.operators") and not item.level
        elif isinstance(item, ast.Attribute):
            fine = not item.attr.startswith("_")
        elif isinstance(item, ast.Name):
            fine = not item.id.startswith("__") or item.id.startswith("__coconut")
        if not fine:
            line = marks.get(getattr(item, "lineno", 0)) or getattr(item, "lineno", "?")
            raise NodeProblem(f"Line {line} is more than nodes and wires, so the canvas cannot draw it. Keep editing it as code.")
    return tree


def load(python: str, file="graph", *, trusted=False):
    """Run compiled code and return the node it defines. An untrusted file is checked first."""
    from .build import Flow
    from . import __dict__ as names
    if not trusted:
        check(python)
    scope = {"__name__": "gruve_graph", "__file__": str(file)}
    exec(compile(python, str(file), "exec", dont_inherit=True), scope)
    found = [value for key, value in scope.items() if isinstance(value, Flow) and value is not names.get(key) and value.spec.path is None]
    if not found:
        raise NodeProblem("This file has no graph. Write @node above a function made of nodes.")
    return found[-1]


def digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def stamp(python: str) -> str:
    """The digest of the Coconut that this Python was compiled from."""
    found = re.search(r"^# Compiled .*?sha256:([0-9a-f]{64})$", python, re.M)
    return found[1] if found else ""


def same(one: Graph, two: Graph) -> bool:
    """Whether two graphs are the same drawing. The order in which boxes were made does not count."""
    trim = lambda graph: {box.name: (box.type, _trim(box.wires), box.values, box.dynamic, box.keep) for box in graph.boxes}
    return (one.name, one.doc.strip(), one.params, one.results) == (two.name, two.doc.strip(), two.params, two.results) and trim(one) == trim(two)


def _trim(wires):
    return tuple(wires)


__all__ = ["check", "digest", "load", "same", "stamp", "types", "value_code", "write"]
