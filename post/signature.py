"""Read a node's inputs and outputs from its `def process(...)` line, without running the file.

    def process(said: Transcript) -> Transcript: ...       one input, one output
    def process(said: str) -> str: ...                     the same, with only the words
    def process(said: str) -> bool: ...                    any type is an output. The next node receives the value
    def process(said: str) -> None: ...                    a terminal node: no output
    def process(title: str, body: str) -> str: ...         two inputs, in wire order
    def process(said: str) -> Route: ...                   one output per field of the class Route in this file
    def process(said: str) -> Iterator[str]: ...           one output that sends several times

The return type is required. It is what Studio draws, so a node without one shows `problem`.
"""
from __future__ import annotations

import ast
from dataclasses import dataclass

MISSING = ('process has no return type. Write what it returns before the colon, such as "-> str", '
           'or "-> None" when nothing leaves this node.')
SEVERAL = {"Iterator", "AsyncIterator", "Iterable", "AsyncIterable", "Generator", "AsyncGenerator"}
LISTS = {"list", "tuple", "Sequence", "List", "Tuple"}
ANYTHING = {"Any", "object"}


@dataclass(frozen=True)
class Signature:
    """What one node takes and gives.

    inputs:  the parameter names of process, in order.
    takes:   the type written for each parameter. "" when none is written.
    outputs: () for a terminal node, ("",) for one output, or the field names of the returned class.
    types:   the type of each output, as written.
    returns: the type of the whole returned value, as written, without "| None".
    several: whether the node can send more than once, because it returns an Iterator.
    problem: a sentence that says what to write when the signature cannot be read. Else "".
    """
    inputs: tuple[str, ...] = ()
    outputs: tuple[str, ...] = ("",)
    problem: str = ""
    takes: tuple[str, ...] = ()
    types: tuple[str, ...] = ("",)
    returns: str = ""
    several: bool = False

    @property
    def terminal(self):
        return not self.outputs and not self.problem

    @property
    def named(self):
        return tuple(name for name in self.outputs if name)

    def type_of(self, port=""):
        """The type on a wire from this node: one field's, or the whole value's."""
        if port and port in self.outputs:
            return self.types[self.outputs.index(port)]
        return self.returns

    def labels(self):
        """One line per output for the canvas: "str", or "story: str"."""
        return tuple(f"{name}: {kind}" if name else kind for name, kind in zip(self.outputs, self.types))


def _unquote(node):
    """An annotation as a tree. A quoted annotation is read as if it had no quotes."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        try:
            return ast.parse(node.value, mode="eval").body
        except SyntaxError:
            return node
    return node


def _text(node):
    return ast.unparse(_unquote(node)) if node is not None else ""


def _name(node):
    return node.id if isinstance(node, ast.Name) else node.attr if isinstance(node, ast.Attribute) else ""


def _sides(node):
    """The members of `A | B | None` or `Optional[A]`, as trees."""
    node = _unquote(node)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.BitOr):
        return [*_sides(node.left), *_sides(node.right)]
    if isinstance(node, ast.Subscript) and _name(node.value) == "Optional":
        return [*_sides(node.slice), ast.Constant(None)]
    if isinstance(node, ast.Subscript) and _name(node.value) == "Union":
        parts = node.slice.elts if isinstance(node.slice, ast.Tuple) else [node.slice]
        return [side for part in parts for side in _sides(part)]
    return [node]


def _is_none(node):
    return isinstance(node, ast.Constant) and node.value is None


def _without_none(node):
    return " | ".join(ast.unparse(side) for side in _sides(node) if not _is_none(side))


def members(annotation: str) -> set[str]:
    """The plain type names an annotation allows: "Route | None" gives {"Route"}, "list[str]" gives {"list"}."""
    if not annotation.strip():
        return set()
    try:
        tree = ast.parse(annotation, mode="eval").body
    except SyntaxError:
        return {annotation.strip()}
    found = set()
    for side in _sides(tree):
        if _is_none(side):
            continue
        found.add(_name(side.value if isinstance(side, ast.Subscript) else side) or ast.unparse(side))
    return found


def inner(annotation: str) -> str:
    """What a list annotation holds: "list[str]" gives "str". "" when it does not say."""
    try:
        tree = ast.parse(annotation, mode="eval").body
    except SyntaxError:
        return ""
    for side in _sides(tree):
        if isinstance(side, ast.Subscript) and _name(side.value) in LISTS:
            first = side.slice.elts[0] if isinstance(side.slice, ast.Tuple) and side.slice.elts else side.slice
            return ast.unparse(first)
    return ""


def fits(sent: str, wanted: str) -> bool:
    """Whether a value declared as `sent` may go into a parameter declared as `wanted`.

    Only what is written is compared. A parameter without a type takes anything. A Transcript goes
    into a `str` parameter as its words, and text goes into a `Transcript` parameter as a new one.
    """
    have, want = members(sent), members(wanted)
    if not want or not have or want & ANYTHING or have & ANYTHING:
        return True
    if "Transcript" in have and "str" in want or "str" in have and "Transcript" in want:
        have = have - {"Transcript", "str"}
    if "float" in want:
        have = have - {"int"}
    return have <= want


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
    given = (*args.posonlyargs, *args.args)
    inputs, takes = tuple(a.arg for a in given), tuple(_text(a.annotation) for a in given)
    if not inputs or args.vararg or args.kwarg or args.kwonlyargs:
        return Signature(inputs, takes=takes, problem="process takes what arrives as its parameter: def process(said: str) -> str:")
    if function.returns is None:
        return Signature(inputs, takes=takes, problem=MISSING)
    returns, several = _unquote(function.returns), False
    if isinstance(returns, ast.Subscript) and _name(returns.value) in SEVERAL:
        several = True
        returns = _unquote(returns.slice.elts[0] if isinstance(returns.slice, ast.Tuple) and returns.slice.elts
                           else returns.slice)
    whole = _without_none(returns)
    if not whole:
        return Signature(inputs, (), takes=takes, types=(), several=several)
    for node in tree.body:
        if isinstance(node, ast.ClassDef) and node.name == whole:
            fields = [(item.target.id, _without_none(item.annotation) or _text(item.annotation)) for item in node.body
                      if isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name)
                      and _name(getattr(_unquote(item.annotation), "value", _unquote(item.annotation))) != "ClassVar"]
            if fields:
                return Signature(inputs, tuple(name for name, _ in fields), takes=takes,
                                 types=tuple(kind for _, kind in fields), returns=whole, several=several)
    return Signature(inputs, takes=takes, types=(whole,), returns=whole, several=several)
