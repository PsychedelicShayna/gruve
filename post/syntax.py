"""Parse a drawable Python module without importing it. Never rewrite arbitrary scripts."""
import ast
from dataclasses import dataclass

from .diagram import Diagram, bind, node, paste, source


HEADER = """#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

"""
FOOTER = """
if __name__ == "__main__":
    run(process)
"""
OPERATIONS = {"source": source, "node": node, "paste": paste}


@dataclass(frozen=True)
class Line:
    body: str
    before: str
    after: str


@dataclass(frozen=True)
class Document:
    diagram: Diagram
    initial: str
    lines: dict[str, Line]
    end: str
    newline: str

    def write(self, diagram):
        """Leave imports, docstrings, user formatting and comments on unchanged bindings intact."""
        diagram.validate()
        previous = self.diagram.names
        parts = [self.initial]
        removed = ""
        for old, entry in self.lines.items():
            if old != "process" and old not in diagram.names:
                removed += entry.before
                for comment in (entry.body.splitlines()[1:] + [entry.after]):
                    if comment.strip().startswith("#"):
                        removed += comment.strip() + self.newline

        def append(name, unchanged, code):
            entry = self.lines.get(name, Line("", "", self.newline))
            parts.extend((entry.before, entry.body if unchanged and name in self.lines else code, entry.after or self.newline))

        for b in diagram.ordered():
            append(b.name, previous.get(b.name) == b, b.code())
        parts.append(removed)
        append("process", diagram.outputs == self.diagram.outputs,
               "process = graph(" + ", ".join(diagram.outputs) + ")")
        parts.append(self.end)
        return "".join(parts)


def create(diagram=None):
    if diagram is None:
        diagram = bind({"said": source()}, ())
    return Document(Diagram((), ()), HEADER, {}, FOOTER, "\n").write(diagram)


def _argument(arg, scope):
    if isinstance(arg, ast.Name) and arg.id in scope:
        return scope[arg.id]
    if isinstance(arg, ast.Constant) and type(arg.value) is str:
        return arg.value
    if (isinstance(arg, ast.Subscript) and isinstance(arg.value, ast.Name)
            and arg.value.id in scope and isinstance(arg.slice, ast.Constant)):
        return scope[arg.value.id][arg.slice.value]
    raise ValueError(f"Use a binding, a quoted file or a named port on line {arg.lineno}.")


def read(text: str) -> Document:
    """Only names, string literals, named ports and the fixed graph calls are drawable."""
    if len(text) > 512 * 1024:
        raise ValueError("This module is too large for the canvas.")
    try:
        tree = ast.parse(text)
    except SyntaxError as error:
        raise ValueError(f"Line {error.lineno} · {error.msg}") from None
    body = tree.body[int(ast.get_docstring(tree) is not None):]
    if not body or not isinstance(body[0], ast.ImportFrom):
        raise ValueError("This is a Python function. Edit its source or add it to a graph.")
    imports = body[0]
    if (imports.module != "gruve.post" or imports.level or any(a.asname for a in imports.names)
            or {a.name for a in imports.names} != set(OPERATIONS) | {"graph", "run"}):
        raise ValueError("Keep the gruve.post graph imports to edit wires on the canvas.")
    if len(body) < 3:
        raise ValueError("A graph needs a source and a process binding.")
    body = body[1:]
    if ast.dump(body[-1]) == ast.dump(ast.parse(FOOTER).body[0]):
        body = body[:-1]
    lines = text.splitlines(keepends=True)
    start = body[0].lineno - 1
    previous = start
    entries, scope = {}, {}
    diagram = None
    for stmt in body:
        if (not isinstance(stmt, ast.Assign) or len(stmt.targets) != 1 or not isinstance(stmt.targets[0], ast.Name)
                or not isinstance(stmt.value, ast.Call) or stmt.lineno - 1 < previous or stmt.col_offset):
            raise ValueError(f"Line {stmt.lineno} uses custom Python. Keep editing it in Source.")
        name, call = stmt.targets[0].id, stmt.value
        inner = call.func
        if (isinstance(inner, ast.Call) and isinstance(inner.func, ast.Name) and inner.func.id == "node"
                and len(inner.args) == 1 and call.args):
            # node("x.py")(said) is node("x.py", said): the file first, the wires in a second call.
            call = ast.Call(inner.func, [*inner.args, *call.args], [*inner.keywords, *call.keywords])
        if not isinstance(call.func, ast.Name):
            raise ValueError(f"Line {stmt.lineno} uses custom Python. Keep editing it in Source.")
        op = call.func.id
        if name in entries or diagram is not None or len(entries) > 256:
            raise ValueError("Use unique names and finish with process = graph(…).")
        args = [_argument(arg, scope) for arg in call.args]
        if name == "process" and op == "graph" and not call.keywords:
            diagram = bind(scope, args)
        elif op in OPERATIONS and name != "process":
            if len(call.keywords) > 1 or any(k.arg != "when" for k in call.keywords):
                raise ValueError(f"Check the arrival rule on {name}.")
            kwargs = {k.arg: _argument(k.value, scope) for k in call.keywords}
            if op == "node" and (not args or not isinstance(args[0], str)):
                raise ValueError(f"Choose a file for {name}.")
            try:
                scope[name] = OPERATIONS[op](*args, **kwargs)
            except TypeError:
                raise ValueError(f"Check the arguments on {name}.") from None
        else:
            raise ValueError(f"Line {stmt.lineno} is custom Python. Open it in Source.")
        suffix = lines[stmt.end_lineno - 1].encode()[stmt.end_col_offset:].decode()
        if suffix.strip() and not suffix.lstrip().startswith("#"):
            raise ValueError("Put each binding on its own line.")
        part = "".join(lines[stmt.lineno-1:stmt.end_lineno])
        entries[name] = Line(part.removesuffix(suffix), "".join(lines[previous:stmt.lineno-1]), suffix)
        previous = stmt.end_lineno
    if diagram is None:
        raise ValueError("Finish with process = graph(…).")
    return Document(diagram, "".join(lines[:start]), entries, "".join(lines[previous:]),
                    "\r\n" if "\r\n" in text else "\n")
