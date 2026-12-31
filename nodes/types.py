"""The types on wires: what a type is, whether one fits another, and whether a value is one.

A type is written as in Python: `str`, `list[dict[str, str]]`, `str | None`, `Any`. A single capital
letter is a type variable. It takes the type of what is wired in, so `append(items: list[A], *item: A)`
sends a `list[dict[str, str]]` on when that is what came in.
"""
from __future__ import annotations

import ast
from enum import Enum
from functools import lru_cache
import types as python_types
import typing


class Fit(Enum):
    NO = 0
    YES = 1
    MAYBE = 2  # It fits when there is a value. Without one, the path ends here.

    def __bool__(self):
        return self is not Fit.NO


ANY, NONE = ("name", "Any"), ("name", "None")
SHAPES = {"list": 1, "set": 1, "dict": 2}


@lru_cache(maxsize=4096)
def parse(text: str):
    """A type as a tuple tree. ValueError says what is wrong with it."""
    text = str(text).strip()
    if not text:
        return ANY
    try:
        return _tree(ast.parse(text, mode="eval").body)
    except (SyntaxError, RecursionError):
        raise ValueError(f"{text!r} is not a type. Write one such as str, list[str] or dict[str, int].") from None


def _tree(node):
    if isinstance(node, ast.Constant) and node.value is None:
        return NONE
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return parse(node.value)
    if isinstance(node, ast.Name):
        return ("var", node.id) if len(node.id) == 1 and node.id.isupper() else ("name", {"object": "Any"}.get(node.id, node.id))
    if isinstance(node, ast.Attribute):
        return ("name", node.attr)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.BitOr):
        return union(_tree(node.left), _tree(node.right))
    if isinstance(node, ast.Subscript):
        head = _tree(node.value)[1]
        parts = node.slice.elts if isinstance(node.slice, ast.Tuple) else [node.slice]
        parts = [part for part in parts if not (isinstance(part, ast.Constant) and part.value is Ellipsis)]
        inner = tuple(_tree(part) for part in parts)
        if head == "Optional":
            return union(*inner, NONE)
        if head == "Union":
            return union(*inner)
        head = {"List": "list", "Dict": "dict", "Set": "set", "Tuple": "tuple"}.get(head, head)
        if head in SHAPES and len(inner) != SHAPES[head]:
            raise ValueError(f"{head} takes {SHAPES[head]} type{'s' * (SHAPES[head] > 1)} in its brackets.")
        return ("of", head, inner)
    raise ValueError(f"{ast.unparse(node)!r} is not a type.")


def union(*items):
    flat = []
    for item in items:
        for one in (item[1] if item[0] == "union" else (item,)):
            if one not in flat:
                flat.append(one)
    if ANY in flat:
        return ANY if NONE not in flat else ("union", (ANY, NONE))
    flat.sort(key=lambda item: item == NONE)  # None is written last.
    return flat[0] if len(flat) == 1 else ("union", tuple(flat))


def show(tree) -> str:
    if tree[0] in ("name", "var"):
        return tree[1]
    if tree[0] == "union":
        return " | ".join(map(show, tree[1]))
    return f"{tree[1]}[{', '.join(map(show, tree[2]))}]"


def text_of(annotation) -> str:
    """A type object or its text, as text: `list[str]`, `str | None`, the name of an enum."""
    if annotation is None or annotation is type(None):
        return "None"
    if isinstance(annotation, str):
        return show(parse(annotation))
    if annotation is typing.Any:
        return "Any"
    if isinstance(annotation, typing.TypeVar):
        return annotation.__name__
    if isinstance(annotation, python_types.UnionType) or typing.get_origin(annotation) is typing.Union:
        return show(union(*(parse(text_of(part)) for part in typing.get_args(annotation))))
    if origin := typing.get_origin(annotation):
        return show(("of", origin.__name__, tuple(parse(text_of(part)) for part in typing.get_args(annotation) if part is not Ellipsis)))
    return getattr(annotation, "__name__", str(annotation))


def _sides(tree):
    return tree[1] if tree[0] == "union" else (tree,)


def _shape(tree):
    """`list` without brackets is a list of anything."""
    if tree[0] == "name" and tree[1] in SHAPES:
        return ("of", tree[1], (ANY,) * SHAPES[tree[1]])
    return tree


def fits(sent, wanted, bound=None) -> Fit:
    """Whether a wire that carries `sent` may go into a socket that takes `wanted`.

    `bound` collects what the type variables stand for. A variable never refuses: it widens to a
    union, so that the output of the node says honestly what is in it.
    """
    sent, wanted = (parse(item) if isinstance(item, str) else item for item in (sent, wanted))
    bound = {} if bound is None else bound
    if sent == NONE:
        return Fit.YES if wanted in (ANY, NONE) or NONE in _sides(wanted) else Fit.NO
    if NONE in _sides(sent) and wanted[0] != "var" and wanted != ANY and NONE not in _sides(wanted):
        rest = union(*(side for side in _sides(sent) if side != NONE))
        return Fit.MAYBE if fits(rest, wanted, bound) else Fit.NO
    if sent[0] == "union":
        return Fit.YES if all(fits(side, wanted, bound) is Fit.YES for side in sent[1]) else Fit.NO
    if wanted[0] == "union":
        plain = [side for side in wanted[1] if side[0] != "var"]
        return Fit.YES if any(fits(sent, side, bound) is Fit.YES for side in (*plain, *(s for s in wanted[1] if s[0] == "var"))) else Fit.NO
    if wanted[0] == "var":
        known = bound.get(wanted[1])
        if known is None or known != ANY and fits(known, sent, dict(bound)) is Fit.YES:
            bound[wanted[1]] = sent
        elif fits(sent, known, dict(bound)) is not Fit.YES:
            bound[wanted[1]] = union(known, sent)
        return Fit.YES
    if ANY in (sent, wanted):
        for name in _variables(wanted):
            bound.setdefault(name, ANY)
        return Fit.YES
    if sent == wanted or (sent, wanted) in ((("name", "int"), ("name", "float")), (("name", "bool"), ("name", "int"))):
        return Fit.YES
    sent, wanted = _shape(sent), _shape(wanted)
    if sent[0] == wanted[0] == "of" and sent[1] == wanted[1] and len(sent[2]) == len(wanted[2]):
        return Fit.YES if all(fits(a, b, bound) is Fit.YES for a, b in zip(sent[2], wanted[2])) else Fit.NO
    return Fit.NO


def _variables(tree):
    if tree[0] == "var":
        yield tree[1]
    for part in tree[1] if tree[0] == "union" else tree[2] if tree[0] == "of" else ():
        yield from _variables(part)


def fill(tree, bound):
    """The type with its variables replaced by what they stand for. An unknown one is Any."""
    tree = parse(tree) if isinstance(tree, str) else tree
    if tree[0] == "var":
        return bound.get(tree[1], ANY)
    if tree[0] == "union":
        return union(*(fill(part, bound) for part in tree[1]))
    if tree[0] == "of":
        return ("of", tree[1], tuple(fill(part, bound) for part in tree[2]))
    return tree


def optional(tree) -> bool:
    return NONE in _sides(parse(tree) if isinstance(tree, str) else tree)


def maybe(text: str) -> str:
    """The same type, or nothing."""
    return show(union(parse(text), NONE))


def certain(text: str) -> str:
    """The type without None."""
    rest = [side for side in _sides(parse(text)) if side != NONE]
    return show(union(*rest)) if rest else "None"


PLAIN = {"str": str, "int": int, "float": (int, float), "bool": bool, "bytes": bytes, "list": list, "dict": dict,
         "set": set, "tuple": tuple}


def holds(value, wanted, depth=0) -> bool:
    """Whether a value is of the type. Long lists are sampled, and a class it does not know is accepted."""
    wanted = parse(wanted) if isinstance(wanted, str) else wanted
    if wanted == ANY or wanted[0] == "var" or depth > 12:
        return True
    if wanted == NONE or value is None:
        return value is None and (wanted == NONE or NONE in _sides(wanted))
    if wanted[0] == "union":
        return any(holds(value, side, depth) for side in wanted[1])
    kind = PLAIN.get(wanted[1])
    if kind is None:
        return True
    if isinstance(value, bool) and wanted[1] in ("int", "float", "str"):
        return False
    if not isinstance(value, kind):
        return False
    if wanted[0] == "of" and wanted[1] in ("list", "set"):
        return all(holds(item, wanted[2][0], depth + 1) for item in list(value)[:500])
    if wanted[0] == "of" and wanted[1] == "dict":
        return all(holds(k, wanted[2][0], depth + 1) and holds(v, wanted[2][1], depth + 1) for k, v in list(value.items())[:500])
    return True


def name_of(value) -> str:
    """The type of a value as it would be written, for a message."""
    if value is None:
        return "None"
    if isinstance(value, (list, set)) and value:
        inner = {name_of(item) for item in list(value)[:50]}
        return f"{type(value).__name__}[{inner.pop() if len(inner) == 1 else 'Any'}]"
    if isinstance(value, dict) and value:
        keys, items = ({name_of(item) for item in part} for part in (list(value)[:50], list(value.values())[:50]))
        return f"dict[{keys.pop() if len(keys) == 1 else 'Any'}, {items.pop() if len(items) == 1 else 'Any'}]"
    return type(value).__name__
