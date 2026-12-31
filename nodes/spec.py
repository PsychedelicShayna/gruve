"""What a kind of node is: its sockets, its properties and its function.

A node is an ordinary function. Its first line says everything the editor draws:

    def save_json(value: list[Any] | dict[str, Any], *, file: str = "data.json", indent: int = 2) -> None:

- What stands before the `*` are inputs. Each is a socket.
- `*item: A` is a socket that can be there several times. How many is set in the properties.
- What stands after the `*` are properties. Each has a value, or is set to input and gets a socket too.
- What it returns are its outputs. `-> None` ends there, and `-> {"yes": str, "no": str}` has two.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
import inspect
import re
import textwrap
import typing

from . import types


class NodeProblem(Exception):
    """A sentence to show as it is. It names the node and says what to change."""


class Sentinel:
    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return self.name


INPUT = Sentinel("INPUT")      # The value of a property that is read from its socket.
unwired = Sentinel("unwired")  # A socket with nothing in it, written where one is needed to keep the order.
MISSING = Sentinel("MISSING")


@dataclass(frozen=True)
class Port:
    name: str
    type: str = "Any"
    optional: bool = False  # The node runs without it.
    help: str = ""


@dataclass(frozen=True)
class Field:
    """A property. `kind` chooses its editor: text, long, int, float, bool, choice, type, file, model, node or json."""
    name: str
    type: str
    default: object = MISSING
    kind: str = "text"
    choices: tuple = ()
    help: str = ""

    @property
    def socket(self):
        """What its socket takes when it is set to input. The name of a choice may arrive as text."""
        if self.kind == "choice" and self.choices and any(isinstance(c, Enum) for c in self.choices):
            return types.show(types.union(types.parse(self.type), types.parse("str")))
        return "str" if self.kind == "type" else self.type


@dataclass(frozen=True)
class Spec:
    id: str                      # The name of the function, as it is written in the code.
    title: str
    group: str = "Other"
    doc: str = ""
    inputs: tuple[Port, ...] = ()
    several: Port | None = None  # The input that can be there more than once.
    count: int = 1               # How many of those a new node has.
    fields: tuple[Field, ...] = ()
    outputs: tuple[Port, ...] = ()
    noun: str = ""               # What a result is called when nobody names it: `reply`, `loaded`.
    run: object = field(default=None, compare=False, repr=False)
    flow: object = field(default=None, compare=False, repr=False)  # The graph inside, for a node made of nodes.
    source: str = field(default="", compare=False, repr=False)
    path: object = None          # The file, for a node of your own.
    owner: object = field(default=None, compare=False, repr=False)  # What is called in the code.
    early: bool = False          # It is given its inputs as they arrive, to choose among them.
    lost: str = ""               # Why this node is not there. It is still drawn, so that it can be replaced.
    disk: str = ""               # "reads" or "replaces" a file. Two runs that do both take turns.

    def field(self, name):
        return next((item for item in self.fields if item.name == name), None)

    @property
    def signature(self):
        """One line that says what goes in and what comes out."""
        takes = [f"{p.name}: {p.type}" for p in self.inputs]
        if self.several:
            takes.append(f"*{self.several.name}: {self.several.type}")
        gives = [p.type if not p.type.startswith("=") else f"<{p.type[1:]}>" for p in self.outputs]
        out = "None" if not gives else gives[0] if len(gives) == 1 else ", ".join(
            f"{p.name}: {kind}" for p, kind in zip(self.outputs, gives))
        return f"{', '.join(takes) or '()'} -> {out}"


class By(str):
    """An output whose type is what a property says: `-> By("type")`."""


def humane(name):
    words = name.replace("_", " ").strip()
    return words[:1].upper() + words[1:]


def _kind(annotation, given):
    parts = [part for part in typing.get_args(annotation) if part is not type(None)] or [annotation]
    kind = given
    choices = ()
    for part in parts:
        if isinstance(part, type) and issubclass(part, Enum):
            kind, choices = kind or "choice", (*choices, *part)
        elif typing.get_origin(annotation) is typing.Literal:
            kind, choices = "choice", typing.get_args(annotation)
            break
    if types.optional(types.text_of(annotation)) and choices:
        choices = (None, *choices)
    plain = {"str": "text", "int": "int", "float": "float", "bool": "bool"}
    return kind or plain.get(types.certain(types.text_of(annotation)), "json"), choices


def describe(function, *, id=None, title=None, group="Mine", noun="", kinds=None, help=None, count=1, out="", early=False,
             path=None, disk="") -> Spec:
    """Read the kind of node from a function's first line."""
    kinds, help = kinds or {}, help or {}
    id = id or function.__name__
    # Evaluated here and not by typing, which takes the text in By("type") for the name of a type.
    hints = {name: eval(note, function.__globals__) if isinstance(note, str) and not isinstance(note, By) else note
             for name, note in function.__annotations__.items()}
    signature = inspect.signature(function)
    inputs, several, fields = [], None, []
    for item in signature.parameters.values():
        note = hints.get(item.name, typing.Any)
        kind = types.text_of(note)
        if item.kind is item.VAR_POSITIONAL:
            several = Port(item.name, kind, help=help.get(item.name, ""))
        elif item.kind is item.KEYWORD_ONLY:
            if item.name == "keep":
                raise NodeProblem(f"{id}: `keep` is what passes inputs on. Give that property another name.")
            editor, choices = _kind(note, kinds.get(item.name))
            fields.append(Field(item.name, "type" if editor == "type" else kind, MISSING if item.default is item.empty else item.default,
                                editor, choices, help.get(item.name, "")))
        elif item.kind is item.VAR_KEYWORD:
            raise NodeProblem(f"{id}: write each property out. `**{item.name}` cannot be drawn.")
        else:
            inputs.append(Port(item.name, kind, item.default is not item.empty or types.optional(kind), help.get(item.name, "")))
    back = hints.get("return", typing.Any)
    if isinstance(back, dict):
        outputs = tuple(Port(name, types.text_of(kind)) for name, kind in back.items())
    elif isinstance(back, By):
        outputs = (Port(out or "value", f"={back}"),)
    elif back in (None, type(None)):
        outputs = ()
    else:
        outputs = (Port(out or "result", types.text_of(back)),)
    doc = inspect.getdoc(function) or ""
    try:
        text = textwrap.dedent(inspect.getsource(function))
        text = text[re.search(r"^(async )?def ", text, re.M).start():]
    except (OSError, TypeError, AttributeError):
        text = ""
    return Spec(id, title or humane(id), group, doc, tuple(inputs), several, count, tuple(fields), outputs, noun or f"{id}_1",
                function, None, text.rstrip(), path, None, early, disk=disk)
