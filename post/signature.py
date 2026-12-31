"""Read a node's inputs and outputs from its `def process(...)` line, without running the file.

    def process(said: Transcript) -> Transcript: ...       one input, one output
    def process(said: Transcript) -> None: ...             a terminal node: no output
    def process(said: Transcript, hint: Transcript) -> Transcript: ...   two inputs, in wire order
    def process(said: Transcript) -> Routes: ...           one output per field of class Routes(Outputs)

The return type is required. It is what Studio draws, so a node without one shows `problem`.
"""
from __future__ import annotations

import ast
from dataclasses import dataclass

MISSING = ('process has no return type. Write "-> Transcript" before the colon, '
           'or "-> None" when nothing leaves this node.')


@dataclass(frozen=True)
class Signature:
    """What one node takes and gives.

    inputs:  the parameter names of process, in order.
    outputs: () for a terminal node, ("",) for one plain output, or the names of an Outputs class.
    problem: a sentence that says what to write when the signature cannot be read. Else "".
    """
    inputs: tuple[str, ...] = ()
    outputs: tuple[str, ...] = ("",)
    problem: str = ""

    @property
    def terminal(self):
        return not self.outputs and not self.problem

    @property
    def named(self):
        return tuple(name for name in self.outputs if name)


def _text(node):
    """An annotation as written. A quoted annotation is read as if it had no quotes."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        try:
            return _text(ast.parse(node.value, mode="eval").body)
        except SyntaxError:
            return node.value
    return ast.unparse(node)


def _single(node):
    """Whether an annotation means "a Transcript, or several, or nothing this time"."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        try:
            return _single(ast.parse(node.value, mode="eval").body)
        except SyntaxError:
            return False
    if isinstance(node, ast.Name):
        return node.id == "Transcript"
    if isinstance(node, ast.Attribute):
        return node.attr == "Transcript"
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.BitOr):
        sides = [node.left, node.right]
        none = [s for s in sides if isinstance(s, ast.Constant) and s.value is None]
        return len(none) == 1 and all(_single(s) for s in sides if s not in none)
    if isinstance(node, ast.Subscript):
        outer = _text(node.value).split(".")[-1]
        inner = node.slice.elts if isinstance(node.slice, ast.Tuple) else [node.slice]
        if outer in ("tuple", "list", "Sequence", "Iterable", "Optional"):
            return all(_single(item) or isinstance(item, ast.Constant) and item.value is Ellipsis for item in inner)
    return False


def read(source: str) -> Signature | None:
    """The signature of the file's process function. None when the file has none, such as a graph."""
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError, RecursionError):
        return None
    function = next((n for n in tree.body if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))
                     and n.name == "process"), None)
    if function is None:
        return None
    args = function.args
    inputs = tuple(a.arg for a in (*args.posonlyargs, *args.args))
    if not inputs or args.vararg or args.kwarg or args.kwonlyargs:
        return Signature(inputs, problem="process takes the transcript as its parameter: def process(said: Transcript) -> Transcript:")
    returns = function.returns
    if returns is None:
        return Signature(inputs, problem=MISSING)
    if isinstance(returns, ast.Constant) and returns.value is None:
        return Signature(inputs, ())
    if _single(returns):
        return Signature(inputs)
    name = _text(returns)
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name == name:
            if not any(_text(base).split(".")[-1] == "Outputs" for base in node.bases):
                break
            names = tuple(item.target.id for item in node.body
                          if isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name))
            if not names:
                return Signature(inputs, problem=f"class {name} has no outputs. Give it fields, such as "
                                                 "edited: Transcript | None = None")
            return Signature(inputs, names)
    return Signature(inputs, problem=f"process returns {name}, which the graph cannot draw. Return Transcript, None "
                                     "or a class of your own that extends Outputs.")
