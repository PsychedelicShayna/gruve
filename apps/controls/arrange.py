"""The timeline is a draft of the same ordered chain that GRUVE executes."""
from dataclasses import dataclass
from difflib import SequenceMatcher
import re

from ...shape.filters import chain, gallery, source_files

TOOLS = {
    "replace": ("Replace text", "Replace every exact match.", {"find": "", "replace": ""}),
    "prefix": ("Add before", "Put your text before the words.", {"text": ""}),
    "suffix": ("Add after", "Put your text after the words.", {"text": ""}),
    "trim": ("Trim ends", "Remove spaces and empty lines around the words.", {}),
    "spaces": ("Collapse spaces", "Turn runs of spaces and new lines into one space.", {}),
    "lower": ("Lowercase", "Write all words in lowercase.", {}),
    "upper": ("Uppercase", "Write all words in uppercase.", {}),
}
SERVICES = {"openai": "OpenAI", "anthropic": "Anthropic"}
_MENTION = re.compile(r"\b((?:claude|gpt|grok|gemini)-[A-Za-z0-9][A-Za-z0-9.\-]{1,60}[A-Za-z0-9])")


def luna_defaults(mode="preview"):
    return dict(type="luna", mode=mode, repairs=False, context=False)


def title(stage):
    if stage["type"] == "luna":
        return "Luna · " + ("Preview" if stage["mode"] == "preview" else "Use edits")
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
        return "Program"
    if kind == "preset":
        return "Linked pipeline"
    if kind == "replace":
        return f"“{stage['find']}” → “{stage['replace']}”"
    if "text" in stage:
        return f"“{stage['text']}”"
    return TOOLS[kind][1]


def count(number, noun):
    return f"{number} {noun}" + ("" if number == 1 else "s")


def model_name(info):
    return f"{SERVICES[info['provider']]} · {info['model']}"


def inner_step(info):
    """A name for one step inside a linked pipeline, from its public description."""
    if info["kind"] == "luna":
        return "Luna"
    if info["kind"] == "provider":
        return model_name(info)
    name = info["name"].rpartition("/")[2]
    return TOOLS[name][0] if info["kind"] == "builtin" and name in TOOLS else name


@dataclass(frozen=True)
class Facts:
    """What a row can honestly say about a step before running it."""
    icon: str
    kind: str      # python, action, executable, pipeline, tool, luna or missing
    title: str
    subtitle: str
    block: str | tuple
    owner: str     # Which folder holds it, in words
    problem: str = ""
    model: dict | None = None
    row: dict | None = None
    short: str = ""   # The subtitle for a narrow window

    @property
    def titles(self):
        """A narrow column leaves out the provider. The block beside it still names it."""
        return (self.title, self.model["model"]) if self.model else self.title

    @property
    def subtitles(self):
        return (self.subtitle, self.short) if self.short else self.subtitle

    @property
    def sends(self):
        """Known services only. A custom script can use a service nobody declared."""
        if self.model:
            return {SERVICES[self.model["provider"]]}
        steps = self.row["step_info"] if self.kind == "pipeline" and self.row else ()
        return {SERVICES[s["provider"]] for s in steps if s.get("provider") in SERVICES}


def _program(name, kind, model, mention, owner, row, problem):
    whose = "own file" if owner == "this pipeline" else "shared"
    if problem:
        return Facts("missing", kind or "missing", name, owner[0].upper() + owner[1:], problem, owner, problem, model, row)
    if kind == "action":
        return Facts("command", kind, name, f"Final command · {owner}", (f"Runs {name}. Nothing is pasted.", "Nothing is pasted"),
                     owner, "", None, row, f"Command · {whose}")
    if model:
        service = SERVICES[model["provider"]]
        return Facts("model", kind, model_name(model), f"{name} · {owner}",
                     (f"Rewritten by {service}", f"By {service}"), owner, "", model, row, f"{name} · {whose}")
    what = "Python" if kind == "python" else "Program"
    if mention:
        what = f"Mentions {mention}"
    return Facts("script" if kind == "python" else "program", kind, name, f"{what} · {owner}",
                 (f"Runs {name}", "Runs here"), owner, "", None, row, what if mention else f"{what} · {whose}")


def facts(stage, doc, library=None):
    kind = stage["type"]
    if kind == "luna":
        return Facts("luna", kind, title(stage), "OpenAI · only in this pipeline", "", "this pipeline")
    if kind in TOOLS:
        name, description, _ = TOOLS[kind]
        shown = detail(stage) if TOOLS[kind][2] else description
        block = {"replace": shown, "prefix": f"{shown} + your words", "suffix": f"your words + {shown}",
                 "trim": "No spaces at the ends", "spaces": "One space between words", "lower": "all lowercase",
                 "upper": "ALL UPPERCASE"}[kind]
        return Facts("tool", "tool", name, "Built in", " ".join(block.split()), "built in")
    name = stage["name"]
    link = next((row for row in doc[kind+"s"] if row["name"] == name), None)
    guess = "action" if link and link["action"] else "python" if link and link.get("script") else "executable"
    if kind == "file":
        entry = next((e for e in doc.get("entries", ()) if e["name"] == name), {})
        problem = "" if link else f"{name} is missing or not executable"
        return _program(name, entry.get("kind", guess), entry.get("model"), entry.get("mentions"), "this pipeline",
                        None, problem or entry.get("problem", ""))
    row = (library or {}).get(name)
    problem = "" if link else row["error"] if row and row["error"] else (
        "Turn off Luna in the linked pipeline first" if row else f"{name} is not in the library")
    used = f"used by {len(row['used_by'])}" if row and len(row["used_by"]) > 1 else ""
    if row and row["kind"] != "pipeline" or not row and link and (link.get("script") or link["action"]):
        model = row["models"][0] if row and row["models"] else None
        return _program(name, row["kind"] if row else guess, model, None, "shared" + (f", {used}" if used else ""),
                        row, problem)
    inside = [inner_step(info) for info in row["step_info"]] if row else []
    subtitle = " · ".join(s for s in ("Linked pipeline", count(len(inside), "step") if row else "", used) if s)
    if problem:
        return Facts("missing", "pipeline", name, "Linked pipeline", problem, "linked", problem, None, row)
    action = link["action"]
    block = f"Ends in {inside[-1]}. Nothing is pasted." if action and inside else "  →  ".join(inside) or "No steps yet"
    block = (block, "Nothing is pasted" if action else count(len(inside), "step") + " inside")
    return Facts("pipeline", "pipeline", name, subtitle, block, "linked", "", None, row,
                 f"Linked · {count(len(inside), 'step')}")


def read(home, name):
    """The open document and the whole library from one consistent look at the disk."""
    with chain.lock(home, shared=True):
        view = gallery.Library(home)
        doc = view.document(name)
        path = view.paths[name]
        for entry in doc["entries"]:
            if entry["kind"] == "python" and entry["editable"] and not entry.get("model"):
                # A hint for hand-written scripts. Reading never runs one.
                try:
                    source = source_files.read(path / entry["name"] if path.is_dir() else path)
                except (OSError, ValueError):
                    continue
                if found := _MENTION.search(source):
                    entry["mentions"] = found[1]
        return doc, view.rows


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

    @property
    def changes(self):
        """How many steps differ from the saved order."""
        before, after = ([repr(sorted(s.items())) for s in steps] for steps in (self.doc["stages"], self.steps))
        return sum(max(b-a, d-c) for tag, a, b, c, d in
                   SequenceMatcher(None, before, after, autojunk=False).get_opcodes() if tag != "equal")

    def link(self, step):
        """The saved description of a file or library item, or None if it is gone."""
        kind = step["type"]
        if kind in ("preset", "file"):
            return next((row for row in self.doc[kind+"s"] if row["name"] == step["name"]), None)

    def missing(self, step):
        return step["type"] in ("preset", "file") and self.link(step) is None

    def action(self, step):
        row = self.link(step)
        return bool(row and row["action"])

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
            yield Entry({"type": kind, **fields}, "Built in", description)
        yield Entry(luna_defaults(), "Settings", "OpenAI · Off until you turn it on.")

    def change(self, steps, index):
        if steps == self.steps:
            return
        if any(self.action(step) for step in steps[:-1]):
            raise ValueError("A final command must stay last, and there can be only one.")
        if any(s["type"] == "luna" for s in steps[1:]):
            raise ValueError("Luna belongs at the start of the pipeline.")
        if steps and steps[0]["type"] == "luna" and self.action(steps[-1]):
            raise ValueError("Luna needs pasted text. Turn it off before adding a final command.")
        self.undo_stack.append((self.steps, index))
        self.undo_stack = self.undo_stack[-64:]
        self.redo_stack.clear()
        self.steps = steps

    def add(self, step, selected=None):
        if step["type"] == "luna":
            if self.luna or self.terminal:
                raise ValueError("Use Luna once, on a pipeline that delivers text.")
            self.change([step, *self.steps], selected)
            return 0
        if self.terminal and self.action(step):
            raise ValueError("Remove the current final command before adding another one.")
        index = len(self.steps) - int(self.terminal)
        if isinstance(selected, int) and not self.action(step):
            index = min(index, selected + 1)
        self.change([*self.steps[:index], step, *self.steps[index:]], selected)
        return index

    def set_luna(self, step, selected=None):
        """Turn Luna on, change it, or turn it off with None. The numbered steps keep their order."""
        rest = self.steps[int(bool(self.luna)):]
        if step and rest and self.action(rest[-1]):
            raise ValueError("Luna needs pasted text. Remove the final command first.")
        self.change([step, *rest] if step else rest, selected)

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

    def save(self, home, **consent):
        doc = self.doc
        if "stamp" not in doc:
            # A legacy document covers the order and every executable, but not
            # the Gallery's own stamp. Accept only the version it describes.
            current = gallery.document(home, doc["name"])
            if current["revision"] != doc["revision"]:
                raise gallery.Changed("The pipeline changed since opening. Compare before saving.")
            doc = current
        return gallery.save(home, doc["name"], doc["stamp"], self.steps, [], native=True,
                            references=doc["references"], **consent)
