"""Everything that `from gruve.nodes import *` brings.

A node is any Python function and a wire is a name, so most of what you need is Python itself.
Here is the rest: marking a graph, delivering words, waiting for more than one answer, and asking a
model. You are reading the code that runs.
"""
from collections import namedtuple
from functools import wraps

from . import now


class Value(str):
    """The words on a wire. This is ordinary text that also knows where it comes from.

    `origin` names the node that made the words, also after `first` or `or` chose between several.
    `data` is what functions attached on the way: return Value(text, language="en") to attach something.
    """

    origin: str
    data: dict

    def __new__(cls, text="", **data):
        value = super().__new__(cls, text)
        value.origin, value.data = "", data
        return value


# Marks -------------------------------------------------------------------------------------


def graph(function):
    """Mark a function that only wires others. Its lines run at the same time, as soon as they can.

    Every line binds a name, calls something or returns. The canvas draws exactly those lines.
    """
    @wraps(function)
    def start(*values, **named):
        from . import engine
        return engine.run_graph(function, values, named)
    start.wiring = function
    return start


def effect(function):
    """Mark a function that changes something outside. A test only says what it would do.

    If the function returns nothing, its first input goes on, so `paste` can stand in the middle.
    """
    @wraps(function)
    def perform(*values, **named):
        task = now.running.get()
        result = task.perform(function, values, named) if task else function(*values, **named)
        return next(iter(values or named.values()), None) if result is None else result
    return perform


# Deliver -----------------------------------------------------------------------------------


def as_text(value):
    """Lines for a list, and the text of anything else."""
    return "\n".join(map(str, value)) if isinstance(value, (list, tuple)) else str(value)


@effect
def paste(text):
    """Paste at the cursor once the whole graph is done. A list is pasted as lines.

    With more than one paste, the texts follow each other in the order of the graph.
    """
    # The run collects the words and hands them over at its end, so there is nothing to do here.


@effect
def copy(text):
    """Put text on the clipboard."""
    from gruve.deliver.desktop import copy_clipboard
    copy_clipboard(as_text(text))


@effect
def notify(text, title="GRUVE"):
    """Show a desktop notification."""
    import subprocess
    shown = subprocess.run(["notify-send", "--app-name=GRUVE", "--", title, as_text(text)], capture_output=True,
                           text=True, timeout=10)
    if shown.returncode:
        raise RuntimeError(f"nothing shows notifications here. {shown.stderr.strip()}")


@effect
def append(text, path):
    """Add a line at the end of a file: "log.md" in your folder, or "~/notes/log.md"."""
    file = now.folder.resolve(path)
    file.parent.mkdir(parents=True, exist_ok=True)
    with open(file, "a", encoding="utf-8") as lines:
        lines.write(as_text(text) + "\n")


# Wait --------------------------------------------------------------------------------------


def first(*values) -> Value:
    """Take whichever comes first and stop the others. One that fails or is empty does not count.

    For a fixed order of preference, write `polished or heard` instead.
    """
    # In a graph the run waits for them together. Elsewhere all of them are already here.
    return next((value for value in values if value), None)


def within(value, seconds: float = 4):
    """Stop waiting for a value that takes longer than this, or that fails: `within(answer) or heard`."""
    # In a graph the run counts from when the value starts being made. Elsewhere it is already here.
    return value


def each(function, items):
    """Call a function on every item at the same time. The results keep their order, without empty ones."""
    task = now.running.get()
    results = task.each(function, items) if task else [function(item) for item in items]
    return [result for result in results if result is not None]


# Models ------------------------------------------------------------------------------------


Model = namedtuple("Model", "provider name effort tier thinking", defaults=("low", "default", "disabled"))

HAIKU = Model("anthropic", "claude-haiku-5-5")
LUNA = Model("openai", "gpt-6-luna", tier="priority")
JEV = Model("openrouter", "typesafe/jev-1.16")


def ask(text, instructions, model=HAIKU):
    """Ask a model to work on text. Instructions can be a file: ask(heard, prompt("prompts/tidy.md"))."""
    from gruve.post import models
    return now.wait_for(models.ask(models.Model(*model), as_text(text), instructions=str(instructions)))


def score(text, model=JEV, **questions):
    """Ask yes-or-no questions about text: score(heard, urgent="Is it urgent?")["urgent"] is from 0 to 1."""
    from gruve.post import models
    return now.wait_for(models.score(models.Model(*model), as_text(text), **questions))


def prompt(path):
    """The text of a file in your folder, wherever the code that asks for it is."""
    return now.folder.read(path)
