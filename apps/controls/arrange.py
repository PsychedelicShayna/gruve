"""The timeline is a draft of the same ordered chain that GRUVE executes."""
from dataclasses import dataclass
from ...shape.filters import chain

TOOLS = {
    "replace": ("Replace text", "Replace every exact match.", {"find": "", "replace": ""}),
    "prefix": ("Add prefix", "Insert text before the transcript.", {"text": ""}),
    "suffix": ("Add suffix", "Append text after the transcript.", {"text": ""}),
    "trim": ("Trim", "Remove surrounding whitespace.", {}),
    "spaces": ("Collapse spaces", "Turn whitespace runs, including newlines, into one space.", {}),
    "lower": ("Lowercase", "Convert the transcript to lowercase.", {}),
    "upper": ("Uppercase", "Convert the transcript to uppercase.", {}),
}


def luna_defaults():
    return dict(type="luna", mode="preview", repairs=False, context=False)


def title(stage):
    if stage["type"] == "luna":
        return "Luna · " + ("Preview" if stage["mode"] == "preview" else "Apply")
    return stage["name"] if "name" in stage else TOOLS[stage["type"]][0]


def detail(stage, doc=None):
    kind = stage["type"]
    if kind == "luna":
        options = "Commands and spelling" if stage["repairs"] else "Commands"
        history = "Recent context · 60 s" if stage["context"] else "Current recording only"
        return f"OpenAI · {options} · {history}"
    if doc is not None and kind in ("file", "preset"):
        if any(row["name"] == stage["name"] and row.get("script") for row in doc[kind+"s"]):
            return "Python script" if kind == "file" else "Shared Python script"
    if kind == "file":
        return "Executable"
    if kind == "preset":
        return "Linked pipeline"
    if kind == "replace":
        return f"“{stage['find']}” → “{stage['replace']}”"
    if "text" in stage:
        return f"“{stage['text']}”"
    return TOOLS[kind][1]


@dataclass(frozen=True)
class Entry:
    stage: dict
    group: str
    description: str
    action: bool = False


class Draft:
    def __init__(self, doc):
        self.doc = doc
        self.steps = list(doc["stages"])
        self.undo_stack = []
        self.redo_stack = []

    @property
    def dirty(self):
        return self.steps != self.doc["stages"]

    def action(self, step):
        kind = step["type"]
        if kind not in ("preset", "file"):
            return False
        return next(row["action"] for row in self.doc[kind+"s"] if row["name"] == step["name"])

    @property
    def terminal(self):
        return bool(self.steps and self.action(self.steps[-1]))

    @property
    def luna(self):
        if self.steps and self.steps[0]["type"] == "luna":
            return self.steps[0]

    def entries(self):
        for kind, group in (("file", "In this pipeline"), ("preset", "Library")):
            for row in self.doc[kind+"s"]:
                stage = {"type": kind, "name": row["name"]}
                action = row["action"]
                item = ("Final action · handles delivery" if action else
                        "Python script" if kind == "file" and row.get("script") else
                        "Shared Python script" if row.get("script") else detail(stage))
                yield Entry(stage, group, item, action)
        for kind, (_, description, fields) in TOOLS.items():
            yield Entry({"type": kind, **fields}, "Built-in", description)
        yield Entry(luna_defaults(), "Speech editing", "OpenAI · Ask Luna to edit as you speak. "
                    "Try an example, then choose Preview or Apply.")

    def change(self, steps, index):
        if steps == self.steps:
            return
        if any(self.action(step) for step in steps[:-1]):
            raise ValueError("Only one action can run. It must be the last step.")
        if any(s["type"] == "luna" for s in steps[1:]):
            raise ValueError("Luna belongs at the start of the pipeline.")
        if steps and steps[0]["type"] == "luna" and self.action(steps[-1]):
            raise ValueError("Remove Luna before adding a final action.")
        self.undo_stack.append((self.steps, index))
        self.undo_stack = self.undo_stack[-64:]
        self.redo_stack.clear()
        self.steps = steps

    def add(self, step, selected=None):
        if step["type"] == "luna":
            if self.luna or self.terminal:
                raise ValueError("Use one Luna step on a pipeline with text delivery.")
            self.change([step, *self.steps], selected)
            return 0
        if self.terminal and self.action(step):
            raise ValueError("Remove the current action before adding another one.")
        index = len(self.steps) - int(self.terminal)
        if isinstance(selected, int) and not self.action(step):
            index = min(index, selected + 1)
        self.change([*self.steps[:index], step, *self.steps[index:]], selected)
        return index

    def move(self, index, amount):
        target = index + amount
        if not 0 <= target < len(self.steps):
            return index
        steps = self.steps.copy()
        steps.insert(target, steps.pop(index))
        self.change(steps, index)
        return target

    def replace(self, index, step):
        self.change([*self.steps[:index], step, *self.steps[index+1:]], index)

    def remove(self, index):
        self.change([*self.steps[:index], *self.steps[index+1:]], index)
        return min(index, len(self.steps)-1) if self.steps else "delivery"

    def undo(self, selected, *, redo=False):
        source, destination = self.undo_stack, self.redo_stack
        if redo:
            destination, source = source, destination
        if not source:
            return selected
        destination.append((self.steps, selected))
        self.steps, previous = source.pop()
        return previous

    def save(self, home):
        return chain.save(home, self.doc["name"], self.doc["revision"], self.steps)
