"""Convert an earlier library so that every post-processor is a folder. Runs only when asked.

Earlier versions recognised a graph by its `.post.py` ending and accepted loose
files at the top of the library. Now a graph is always <folder>/main.graph.py,
the folder is what you select, and nothing lies loose beside the folders:

    X.post.py              ->  X/main.graph.py   (X is created, or joined if it
                                                  only holds this graph's files)
    F/name.post.py         ->  F/name/main.graph.py
    F/main.post.py         ->  F/main.graph.py   (also F/F.post.py)
    X.py, executable       ->  X/X.py            with X.md and other files of
                                                  the same stem; still one script
    a loose file in use    ->  beside its only user, else unsorted/
    a loose file not used  ->  unsorted/

plan() only reads. apply() does every move, rewrites the links between files,
repoints the active selection and carries the remembered choice and the saved
canvas layouts along, as one change, or changes nothing. Hidden entries and
links at the top level are left alone. A graph keeps a step list that only
puts Luna live editing before it. With any other list it is a conflict.

The second half of this file converts the code inside those folders. Earlier
nodes used Value, Model, ask, respond, score, judge and rank, or only had a
transform(text) function. Earlier cleaners called clean(), or were copies of
the supplied program that ran a command for a token and posted by hand.
review() says for each Python file what it would become or why it is left alone. rewrite() does exactly the reviewed changes
and keeps the files as they were under .before-conversion/ in the library.
"""
from __future__ import annotations

import ast
from contextlib import ExitStack, suppress
from dataclasses import dataclass, replace
import hashlib
import os
from pathlib import Path
import tempfile
import time

from ..core import files as disk_files
from ..core.files import executable
from ..shape.filters import chain, library as disk, source_files
from . import calls, library, signature
from .files import ENTRY

OLD = ".post.py"
UNSORTED = "unsorted"
NOTES = {
    "script": "a script gets a folder of its own",
    "companion": "stays with the script of the same name",
    "used": "goes beside the only file that uses it",
    "shared": "several places use it; their links are updated",
    "unsorted": "nothing uses it",
}


@dataclass(frozen=True)
class Move:
    root: Path
    source: Path
    target: Path
    stamp: tuple | None
    kind: str = "graph"    # graph, script, companion, used, shared or unsorted
    joins: bool = False    # The folder exists already and the file moves into it.
    active: bool = False   # The active selection is this file and follows it.
    conflict: str = ""     # Why this one cannot be converted. apply() refuses the whole plan.

    def describe(self, root=None):
        root = root or self.root
        line = f"{self.source.relative_to(root)} → {self.target.relative_to(root)}"
        if self.conflict:
            return f"{line} · cannot convert: {self.conflict}"
        notes = [NOTES[self.kind]] if self.kind in NOTES else []
        if self.kind == "graph" and self.joins:
            notes.append("into the existing folder")
        if self.active:
            notes.append("stays selected for dictation")
        return f"{line} · {', '.join(notes)}" if notes else line

    __str__ = describe

    def names(self):
        """The selection name before and after, for records that remember a choice by name."""
        old = self.source.relative_to(self.root)
        if len(old.parts) == 2 and old.name == "main" + OLD:
            old = old.parent  # This one shape was already selected as its folder.
        return str(old), str(self.target.parent.relative_to(self.root))


def _graph_target(root, path):
    stem = path.name.removesuffix(OLD)
    if path.parent != root and stem in ("main", path.parent.name):
        return path.with_name(ENTRY)
    return path.parent / stem / ENTRY


def _graphs(root):
    """Ordinary files with the old ending, without following links."""
    for base, dirs, names in os.walk(root, followlinks=False):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d != "__pycache__")
        for name in sorted(names):
            path = Path(base) / name
            if name.endswith(OLD) and name != OLD and not name.startswith(".") and not path.is_symlink():
                yield path


def _programs(folder, leaving=()):
    return sorted(p.name for p in folder.iterdir()
                  if p not in leaving and not p.name.startswith(".") and not p.name.endswith(OLD) and executable(p))


def _graph_obstacle(root, path, target, used):
    """Name what a person has to sort out first. Never guess which file should give way."""
    folder = target.parent
    if os.path.lexists(target):
        return f"{target.relative_to(root)} already exists"
    if not os.path.lexists(folder):
        return ""
    if folder.is_symlink() or not folder.is_dir():
        return f"{folder.relative_to(root)} exists and is not a folder"
    if chain.has_manifest(folder) and not (folder == path.parent and chain.live_graph(folder, path.name)):
        return f"{folder.relative_to(root)} has a step list"
    # Other old graphs in the folder leave it for folders of their own in the same plan.
    if others := _programs(folder, (path,)):
        return (f"{folder.relative_to(root)} also holds the executable {others[0]}. "
                "A post-processor folder has one executable, its graph")
    if folder != path.parent and any(folder.iterdir()) and not any(f.is_relative_to(folder) for f in used):
        return f"{folder.relative_to(root)} exists and this graph uses nothing in it"
    return ""


def _stamp(path):
    info = path.lstat()
    if info.st_nlink != 1:
        raise ValueError("it has a second hard link")
    return source_files.identity(info)


def plan(home):
    """Every file that has to move, with where it would go or why it cannot."""
    root = home.presets
    if not root.is_dir():
        return []
    disk.check_root(home)
    active = disk.active_path(home) if os.path.lexists(home.active_preset) else None
    links = list(library._links(root))
    users = {}
    for entry, _, _, target in links:
        users.setdefault(target, set()).add(entry.path)
    uses = {}
    for entry, _, _, target in links:
        uses.setdefault(entry.path, set()).add(target)
    moves = []

    def add(path, target, kind, check=lambda: ""):
        try:
            stamp = _stamp(path)
            problem = check()
            if not problem and path.parent == root:
                if chain.has_manifest(path) and not (kind == "graph" and chain.live_graph(path, path.name)):
                    problem = f"{path.name} has a step list"
                chain.check_unreferenced(home, path.name)
        except (OSError, ValueError) as error:
            stamp, problem = None, str(error) or type(error).__name__
        if not problem and target.parent != path.parent and os.path.lexists(target):
            problem = f"{target.relative_to(root)} already exists"
        moves.append(Move(root, path, target, stamp, kind, joins=target.parent != path.parent and target.parent.is_dir(),
                          active=bool(active and active.exists() and path.samefile(active)), conflict=problem))

    for path in _graphs(root):
        target = _graph_target(root, path)
        add(path, target, "graph", lambda: _graph_obstacle(root, path, target, uses.get(path, ())))
    loose = [p for p in sorted(root.iterdir()) if not p.name.startswith(".") and not p.is_symlink()
             and p.is_file() and not p.name.endswith(OLD)]
    scripts = [p for p in loose if executable(p)]
    placed = {m.source: m.target.parent for m in moves}
    for path in scripts:
        folder = root / path.stem

        def check(path=path, folder=folder):
            if folder == path:
                return "it has no file extension, so no folder can take its name. Rename it first"
            if os.path.lexists(folder):
                return f"{folder.name} already exists"
            if twin := next((p.name for p in scripts if p != path and p.stem == path.stem), ""):
                return f"{twin} has the same name. A folder would run both, one after the other"
            return ""
        add(path, folder / path.name, "script", check)
        placed[path] = folder
        for other in loose:
            if other not in scripts and other.stem == path.stem and other not in placed:
                add(other, folder / other.name, "companion")
                placed[other] = folder
    rest = [p for p in loose if p not in placed]
    while rest:
        # A file follows what uses it. One that is only used by files still waiting goes with them.
        settled = [p for p in rest if not any(u in rest for u in users.get(p, ()) if u != p)] or rest
        for path in settled:
            homes = {placed.get(u, u.parent) for u in users.get(path, ()) if u != path and u not in rest}
            homes.discard(root)
            folder = next(iter(homes)) if len(homes) == 1 else root / UNSORTED
            add(path, folder / path.name, "used" if len(homes) == 1 else "shared" if homes else "unsorted")
            placed[path] = folder
        rest = [p for p in rest if p not in placed]
    return [replace(m, conflict=m.conflict or _later_obstacle(root, m, moves, links, placed)) for m in moves]


def _later_obstacle(root, move, moves, links, placed):
    """What only shows once every destination is known."""
    if sum(other.target == move.target for other in moves) > 1:
        return f"another file would also become {move.target.relative_to(root)}"
    folder = move.target.parent
    owners = [m for m in moves if m.target.parent == folder and m.kind in ("graph", "script")]
    if len(owners) > 1 and move in owners:
        return f"{owners[0 if owners[0] != move else 1].source.name} would also take the folder {folder.name}"
    if folder == root / UNSORTED and (owners or folder.is_symlink() or os.path.lexists(folder) and (
            not folder.is_dir() or chain.has_manifest(folder) or (folder / ENTRY).exists() or _programs(folder))):
        return f"{UNSORTED} is taken by something that runs. Rename it first"
    for entry, _, ref, asset in links:
        # A prompt found through the script's own filename cannot follow a file that changes its name.
        if ref is None and move.source in (entry.path, asset):
            script = placed.get(entry.path, entry.path.parent) / (ENTRY if entry.path.name.endswith(OLD) else entry.path.name)
            if script.with_suffix(".md") != placed.get(asset, asset.parent) / asset.name:
                return (f"{entry.path.name} finds {asset.name} through its own filename. "
                        "Name that prompt in the code first")
    return ""


def _lists(root, stack, moves):
    """The renames that give each graph with Luna live editing its step list under the new name."""
    for move in moves:
        if move.kind != "graph":
            continue
        folder = move.target.parent
        owner = move.source if move.source.parent == root else folder if folder == move.source.parent else None
        if owner is None or not chain.has_manifest(owner):
            continue
        scratch = Path(stack.enter_context(tempfile.TemporaryDirectory(dir=root, prefix=".studio-")))
        luna = chain.luna_step(chain._read(owner))
        chain.write(scratch / "new", folder, [luna, {"type": "file", "name": ENTRY}])
        yield chain.manifest(owner), scratch / "old"
        yield scratch / "new", folder / ".chain.json"  # The folder itself may not exist yet.


def _layout(folder, path):
    return folder / (hashlib.sha256(str(path).encode()).hexdigest()[:32] + ".json")


def apply(home, moves, *, layouts=None):
    """Do exactly the reviewed plan. Returns the number of files whose links were rewritten.

    `layouts` is Studio's folder of saved canvas positions, which are kept per file path.
    """
    moves = list(moves)
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True), ExitStack() as stack:
        if plan(home) != moves:
            raise ValueError("The library changed since this plan was made. Review it again.")
        if blocked := [m for m in moves if m.conflict]:
            raise ValueError(f"Nothing was changed. {blocked[0].describe()}.")
        if not moves:
            return 0
        active = disk.active_path(home) if os.path.lexists(home.active_preset) else None
        selected = next((m.target.parent for m in moves if m.active), active)
        folders = sorted({m.target.parent for m in moves if not m.target.parent.is_dir()})
        rewritten = library.relocate(home, stack, {m.source: m.target for m in moves},
                                     {m.source: m.stamp for m in moves}, active, selected, folders=folders,
                                     lists=tuple(_lists(home.presets, stack, moves)))
        # The files are in place. What follows only keeps conveniences and may not undo them.
        with suppress(OSError, UnicodeError):
            remembered = home.root / ".last-pipeline"
            names = dict(m.names() for m in moves if m.kind in ("graph", "script"))
            if (new := names.get(remembered.read_text(encoding="utf-8").strip())) is not None:
                disk_files.save(remembered, new)
        for move in moves if layouts is not None else ():
            with suppress(OSError):
                old, new = _layout(Path(layouts), move.source), _layout(Path(layouts), move.target)
                if old.is_file() and not os.path.lexists(new):
                    disk.rename(old, new)
        return rewritten


# ---- The code inside the folders -------------------------------------------------------------

_OLD = ("Value", "Model", "DecisionModel", "Reply", "ask", "respond", "request", "score", "judge", "rank",
        "LUNA", "HAIKU", "JEV", "LUNA_DECISIONS", "prompt")
_MODULES = ("gruve.post", "gruve.post.models", "gruve.post.value")
_PRESETS = {"LUNA": ("Model", ("openai", "gpt-6-luna"), dict(tier="priority")), "HAIKU": ("Model", ("anthropic", "claude-haiku-5-5"), {}),
            "LUNA_DECISIONS": ("DecisionModel", ("openai", "gpt-6-luna"), {}),
            "JEV": ("DecisionModel", ("openrouter", "typesafe/jev-1.16"), {})}
_TEXT = {"openai": "OPENAI_RESPONSES", "anthropic": "ANTHROPIC_MESSAGES", "openrouter": "OPENROUTER_COMPLETIONS"}
_APIS = {("openai", "chat/completions"): "OPENAI_COMPLETIONS", ("openrouter", "responses"): "OPENROUTER_RESPONSES",
         ("openai", "responses"): "OPENAI_RESPONSES", ("anthropic", "messages"): "ANTHROPIC_MESSAGES", ("openrouter", "chat/completions"): "OPENROUTER_COMPLETIONS"}
_DECISIONS = {"openai": "OPENAI_DECISIONS", "openrouter": "OPENROUTER_DECISIONS"}
KEPT = ".before-conversion"


class Unrecognised(ValueError):
    """Why a file is left as it is. The sentence is shown to the person."""


def _literals(call):
    """The arguments of Model(...) when every one of them is written out as text."""
    values = [*call.args, *(k.value for k in call.keywords)]
    if any(k.arg is None for k in call.keywords) or not all(
            isinstance(v, ast.Constant) and (isinstance(v.value, str) or v.value is None) for v in values):
        raise Unrecognised("a Model is built from values that are computed, so its endpoint cannot be read")
    return tuple(a.value for a in call.args), {k.arg: k.value.value for k in call.keywords}


def _target(kind, args, kwargs, api=None):
    """The endpoint constant, the model, the settings an earlier Model meant, and what had to be left out."""
    order = ("provider", "name", "effort", "tier", "thinking") if kind == "Model" else ("provider", "name")
    if len(args) > len(order) or set(kwargs) - set(order) or set(kwargs) & set(order[:len(args)]):
        raise Unrecognised("a Model has arguments this converter does not know")
    given = dict(zip(order, args)) | kwargs
    provider, name = given.get("provider"), given.get("name")
    if not isinstance(name, str) or not name:
        raise Unrecognised("a Model has no model name")
    if kind == "DecisionModel":
        if provider not in _DECISIONS:
            raise Unrecognised(f"there is no decision endpoint for the provider {provider!r}")
        return _DECISIONS[provider], name, {}, []
    if provider not in _TEXT:
        raise Unrecognised(f"there is no endpoint for the provider {provider!r}")
    endpoint = _APIS.get((provider, api)) if api else _TEXT[provider]
    if endpoint is None:
        raise Unrecognised(f"{provider} has no {api} endpoint here")
    settings, dropped = {}, []
    target = calls.TEXT[endpoint]
    # The earlier Model always sent effort, "low" unless written, to OpenAI and Anthropic.
    effort = given.get("effort") or ("low" if provider != "openrouter" else None)
    for key, value in (("effort", effort), ("thinking", given.get("thinking")), ("tier", given.get("tier"))):
        if value is None or key == "tier" and value == "default":
            continue
        try:
            member = calls.SETTINGS[key](value)
        except ValueError:
            raise Unrecognised(f"{key}={value!r} is not a setting any endpoint takes") from None
        if member in target.takes(key):
            settings[key] = member
        else:
            dropped.append(f"{key}={value!r} is left out, because {target.name} does not take it")
    return endpoint, name, settings, dropped


def _import_order(name):
    """Classes first, then functions and modules, each by the alphabet. As the README writes them."""
    return name[0].islower(), name.lower()


class _Node:
    """One earlier node file, rewritten by replacing pieces of its text. Her layout and comments stay."""

    def __init__(self, text):
        self.text, self.tree = text, ast.parse(text)
        self.offsets = calls._offsets(text)
        self.lines = text.splitlines(keepends=True)
        self.edits, self.notes, self.needs = [], [], set()
        self.known = calls.bound(self.tree, {module: _OLD for module in _MODULES})
        self.imports = [stmt for stmt in self.tree.body if isinstance(stmt, ast.ImportFrom) and not stmt.level
                        and stmt.module in _MODULES]
        self.used = {node.id for node in ast.walk(self.tree) if isinstance(node, ast.Name)} | {
            node.arg for node in ast.walk(self.tree) if isinstance(node, ast.arg)}

    def old(self):
        return {key: value for key, value in self.known.items() if value != "prompt"}

    def span(self, node):
        return calls.span(self.text, node, self.offsets)

    def source(self, node):
        start, end = self.span(node)
        return self.text.encode()[start:end].decode()

    def whole_lines(self, stmt):
        return self.offsets[stmt.lineno - 1], self.offsets[stmt.end_lineno]

    def convert(self):
        has_process = any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name == "process" for n in self.tree.body)
        for node in ast.walk(self.tree):
            if (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr in ("to", "bind")
                    and "Value" in self.known.values()):
                raise Unrecognised(f"it routes with .{node.func.attr}(...), which is gone. Return a dataclass with one field "
                                   "for each output")
        models = self.models()
        for node in ast.walk(self.tree):
            if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
                kind = self.known.get(node.func.id)
                if kind in ("ask", "respond"):
                    self.generate(node, kind, models)
                elif kind in ("score", "judge", "rank"):
                    self.decide(node, kind, models)
                elif kind == "request":
                    raise Unrecognised("it calls request(), which sent a body of your own. Use Request(endpoint, body).send_raw() there")
        for name, (stmt, _, uses) in models.items():
            if uses[0] != uses[1]:
                raise Unrecognised(f"the Model in {name} is used for more than a request")
            if stmt is not None:
                self.edits.append((*self.whole_lines(stmt), ""))
        for node in ast.walk(self.tree):
            if isinstance(node, ast.Name) and node.id == "Value" and self.known.get(node.id) == "Value":
                self.edits.append((*self.span(node), "Transcript"))
        self.rewrite_imports()
        raw = self.text.encode()
        last = len(raw) + 1
        for start, end, new in sorted(self.edits, key=lambda edit: (edit[0], edit[1]), reverse=True):
            if end > last:
                raise Unrecognised("two of its requests are written inside each other")
            raw, last = raw[:start] + new.encode() + raw[end:], start
        result = raw.decode()
        try:
            left = calls.bound(ast.parse(result), {module: tuple(n for n in _OLD if n != "prompt") for module in _MODULES})
            read = signature.read(result)
        except SyntaxError:
            left, read = {"?": "?"}, None
        if has_process and read is not None and read.problem and not left:
            raise Unrecognised(read.problem)  # Such as a process without a return type.
        if left or has_process and read is None:
            raise Unrecognised("the converted file would not be a valid node")
        return result, self.notes

    def models(self):
        """{name: (the assignment or None, (kind, args, kwargs), [times read, times read as a request's model])}."""
        found = {}
        for local, name in self.known.items():
            if name in _PRESETS:
                found[local] = (None, _PRESETS[name], [0, 0])
        assigned = {}
        for stmt in ast.walk(self.tree):
            if isinstance(stmt, ast.Assign) and len(stmt.targets) == 1 and isinstance(stmt.targets[0], ast.Name):
                assigned.setdefault(stmt.targets[0].id, []).append(stmt)
        for name, stmts in assigned.items():
            value = stmts[0].value
            if isinstance(value, ast.Call) and isinstance(value.func, ast.Name) and self.known.get(value.func.id) in (
                    "Model", "DecisionModel"):
                if len(stmts) > 1:
                    raise Unrecognised(f"{name} is given a Model more than once")
                found[name] = (stmts[0], (self.known[value.func.id], *_literals(value)), [0, 0])
        for node in ast.walk(self.tree):
            if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id in found:
                found[node.id][2][0] += 1
        return found

    def described(self, node, models):
        """The (kind, args, kwargs) that the first argument of an earlier call names."""
        if isinstance(node, ast.Name) and node.id in models:
            models[node.id][2][1] += 1
            return models[node.id][1]
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and self.known.get(node.func.id) in (
                "Model", "DecisionModel"):
            return (self.known[node.func.id], *_literals(node))
        raise Unrecognised("the model of a request is chosen while it runs, so its endpoint cannot be read")

    def keywords(self, call, allowed, positional):
        if len(call.args) != positional or any(k.arg not in allowed for k in call.keywords):
            raise Unrecognised(f"{self.source(call.func)}() is called in a way this converter does not know")
        return {k.arg: k.value for k in call.keywords}

    def generate(self, call, kind, models):
        given = self.keywords(call, ("instructions", "history", "headers", "body", "api"), 2)
        api = given.get("api")
        if api is not None and not (isinstance(api, ast.Constant) and isinstance(api.value, str)):
            raise Unrecognised("api= is computed")
        what, args, kwargs = self.described(call.args[0], models)
        if what != "Model":
            raise Unrecognised("a DecisionModel is passed to a text request")
        endpoint, name, settings, dropped = _target(what, args, kwargs, api.value if api else None)
        self.notes += dropped
        self.needs |= {"Conversation", "endpoints", *(type(value).__name__ for value in settings.values())}
        arguments = [f"model={calls._written(name)}", *(f"{key}={type(value).__name__}.{value.name}" for key, value in settings.items())]
        for key in ("headers", "body"):
            if key in given:
                arguments.append(f"{key}={self.source(given[key])}")
        if "body" in given:
            self.notes.append("body= is now added to the request as it is; a None in it no longer removes a field")
        start = "Conversation(" + ", ".join(
            [*([f"system={self.source(given['instructions'])}"] if "instructions" in given else []),
             *([f"turns={self.source(given['history'])}"] if "history" in given else [])]) + ")"
        text, tail = self.source(call.args[1]), "" if kind == "respond" else ".text"
        if kind == "respond":
            self.notes.append("reply.usage is now a Usage object (.input, .output, .cached), not a dictionary")
        send = f"endpoints.{endpoint}.send({{chat}}, {', '.join(arguments)})"
        stmt = self.statement(call)
        chat = next((name for name in ("chat", "conversation") if name not in self.used), None)
        if stmt is not None and chat:
            # The turns in plain sight: build the conversation, add the user turn, send it.
            indent = " " * stmt.col_offset
            value = "await " + send.format(chat=chat)
            self.edits.append((*self.whole_lines(stmt), f"{indent}{chat} = {start}\n{indent}{chat}.append_user({text})\n"
                               f"{indent}{self.source(stmt.targets[0])} = {f'({value}){tail}' if tail else value}\n"))
            self.used.add(chat)
            return
        awaited = self.awaited(call)
        value = "await " + send.format(chat=f"{start}.append_user({text})")
        self.edits.append((*self.span(awaited), f"({value}){tail}"))

    def decide(self, call, kind, models):
        if kind == "score":
            if len(call.args) != 2 or any(k.arg is None for k in call.keywords) or not call.keywords:
                raise Unrecognised("score() is called in a way this converter does not know")
            questions = "{" + ", ".join(f'"{k.arg}": {self.source(k.value)}' for k in call.keywords) + "}"
            extra, function = [], "ask_all"
        else:
            given = self.keywords(call, ("rubric", "headers", "body") if kind == "rank" else ("headers", "body"), 3)
            if kind == "rank" and "rubric" not in given:
                raise Unrecognised("rank() has no rubric")
            questions, function = self.source(call.args[2]), "ask_all" if kind == "judge" else "rank"
            extra = [f"{key}={self.source(value)}" for key, value in given.items()]
        _, args, kwargs = self.described(call.args[0], models)
        # Earlier files could pass a Model to score. It meant the same provider's Decisions.
        given = dict(zip(("provider", "name"), args)) | kwargs
        endpoint, name, _, _ = _target("DecisionModel", (given.get("provider"), given.get("name")), {})
        self.needs |= {"endpoints", "judges"}
        new = (f"await judges.{function}(endpoints.{endpoint}, {questions}, {self.source(call.args[1])}, "
               + ", ".join([*extra, f"model={calls._written(name)}"]) + ")")
        if kind == "rank":  # It returned {name: score}, best first. judges.rank returns picks.
            new = "{pick.name: pick.score for pick in " + new + "}"
        self.edits.append((*self.span(self.awaited(call)), new))

    def awaited(self, call):
        found = next((node for node in ast.walk(self.tree) if isinstance(node, ast.Await) and node.value is call), None)
        if found is None:
            raise Unrecognised(f"{self.source(call.func)}() is called without await")
        return found

    def statement(self, call):
        """The assignment `name = await ask(...)` when the call is all of its right side, on lines of its own."""
        for stmt in ast.walk(self.tree):
            if (isinstance(stmt, ast.Assign) and len(stmt.targets) == 1 and isinstance(stmt.targets[0], ast.Name)
                    and isinstance(stmt.value, ast.Await) and stmt.value.value is call):
                before = self.lines[stmt.lineno - 1].encode()[:stmt.col_offset].decode()
                after = self.lines[stmt.end_lineno - 1].encode()[stmt.end_col_offset:].decode()
                if not before.strip() and not after.strip():
                    return stmt
        return None

    def rewrite_imports(self):
        names = []
        for stmt in self.imports:
            for item in stmt.names:
                alias = f" as {item.asname}" if item.asname else ""
                if item.name == "Value":
                    names.append("Transcript" + alias)
                elif item.name not in _OLD or item.name == "prompt":
                    names.append(item.name + alias)
        names += sorted(self.needs - {name.split(" as ")[0] for name in names})
        names = sorted(dict.fromkeys(names), key=_import_order)
        line = "from gruve.post import " + ", ".join(names)
        if len(line) > 110:
            line = "from gruve.post import (" + ", ".join(names) + ")"
        for index, stmt in enumerate(self.imports):
            self.edits.append((*self.span(stmt), line) if index == 0 else (*self.whole_lines(stmt), ""))


def convert_node(text):
    """An earlier node in the new style: (the new text, notes), or None when nothing in it is old.

    Raises Unrecognised with the reason when it uses the old names in a way that cannot be
    rewritten without guessing.
    """
    try:
        node = _Node(text)
    except (SyntaxError, ValueError, RecursionError):
        raise Unrecognised("it is not valid Python") from None
    if not node.old():
        return None
    return node.convert()


def _old_cleaner(source):
    """(details, arguments, call) of a script that calls the removed clean(), exactly as GRUVE wrote it. Else None."""
    if (not isinstance(source, str) or len(source) > 16 * 1024
            or 'gruve' not in source or 'cleanup' not in source):
        return None
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError, RecursionError):
        return None
    body = tree.body[int(ast.get_docstring(tree) is not None):]
    imports = []
    while body and isinstance(body[0], (ast.Import, ast.ImportFrom)):
        imports.append(ast.unparse(body.pop(0)))
    local = 'from gruve.shape.filters.cleanup import clean, instructions, run'
    shared = 'from gruve.shape.filters.cleanup import clean, run'
    if (not set(imports).intersection((local, shared))
            or set(imports) - {local, shared, 'from pathlib import Path', 'import os'}):
        return None
    if len(body) != 2 or not isinstance(body[0], ast.FunctionDef) or body[0].name != 'transform':
        return None
    function, main = body
    if (function.decorator_list or getattr(function, 'type_params', None)
            or function.returns is not None and ast.unparse(function.returns) != 'str'
            or ast.unparse(function.args) != 'text: str'
            or len(function.body) != 1 or not isinstance(function.body[0], ast.Return)
            or ast.unparse(main) != "if __name__ == '__main__':\n    raise SystemExit(run(transform))"):
        return None
    call = function.body[0].value
    if (not isinstance(call, ast.Call) or ast.unparse(call.func) != 'clean'
            or len(call.args) != 1 or ast.unparse(call.args[0]) != 'text'):
        return None
    args = {item.arg: item.value for item in call.keywords}
    if len(args) != len(call.keywords):
        return None
    prompt = args.pop('prompt', None)
    linked = (isinstance(prompt, ast.Call) and ast.unparse(prompt.func) == 'instructions'
              and not prompt.keywords and len(prompt.args) == 2 and ast.unparse(prompt.args[0]) == '__file__'
              and isinstance(prompt.args[1], ast.Constant) and isinstance(prompt.args[1].value, str))
    if prompt is None or not linked and ast.unparse(prompt) not in (
            'instructions(__file__)', "Path(__file__).with_suffix('.md').read_text(encoding='utf-8')"):
        return None
    if ((linked or ast.unparse(prompt) == 'instructions(__file__)') and local not in imports
            or ast.unparse(prompt).startswith('Path(') and 'from pathlib import Path' not in imports):
        return None
    if set(args) - {'provider', 'model', 'tier', 'effort', 'thinking'}:
        return None
    details, overrides = {}, {}
    for key, value in args.items():
        if isinstance(value, ast.Constant) and isinstance(value.value, str):
            details[key] = value.value
        elif key in ('effort', 'thinking') and ast.unparse(value) == {
                'effort': "os.getenv('CLEANUP_EFFORT', 'low')",
                'thinking': "os.getenv('CLEANUP_THINKING', 'disabled')"}[key] and 'import os' in imports:
            overrides[key] = value.args[0].value
            details[key] = value.args[1].value
        else:
            return None
    if details.get('provider') not in ('openai', 'anthropic'):
        return None
    if not source_files._model_id(details['provider'], details.get('model', '')):
        return None
    # Both provider functions accept the same call signature. A hand-edited
    # provider change can leave a harmless option from the previous service.
    unused = 'thinking' if details['provider'] == 'openai' else 'tier'
    if unused in details:
        details['ignored'] = [unused]
        details.pop(unused)
        overrides.pop(unused, None)
    if any(k in details and details[k] not in values for k, values in source_files._OPTIONS.items()):
        return None
    if details['provider'] == 'openai':
        details.setdefault('tier', 'priority')
    else:
        details.setdefault('thinking', 'disabled')
    details.setdefault('effort', 'low')
    if overrides:
        details['overrides'] = overrides
    return details, args, call


_SCRIPT = '''#!/usr/bin/python3 -PS
{head}from gruve.post import {names}
{definitions}

async def process(said: str) -> str:
    chat = Conversation(system={system})
    chat.append_user(f"<transcript>\\n{{said.strip()}}\\n</transcript>")
    reply = await {endpoint}.send(chat, {arguments})
    # The prompt asks for the text alone. Some answers still have the tags around it.
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()


if __name__ == "__main__":
    run(process)
'''


def _cleaner(text, *, endpoint, model, settings, system, names=(), definitions="", extra=(), doc=None):
    """A cleaner in the shape of the supplied ones. `settings` holds Effort, Tier and Thinking members."""
    names = sorted({"Conversation", "run", *names, *(type(v).__name__ for v in settings.values())}, key=_import_order)
    arguments = ", ".join([f"model={calls._written(model)}", *(f"{k}={type(v).__name__}.{v.name}" for k, v in settings.items()),
                           *extra])
    doc = doc or ast.get_docstring(ast.parse(text))
    head = f'\"\"\"{doc}\"\"\"\n' if doc and '"' not in doc and "\\" not in doc else ""
    return _SCRIPT.format(head=head, names=", ".join(names), definitions=definitions and f"\n{definitions}\n", system=system,
                          endpoint=endpoint, arguments=arguments)


def convert_script(text, name):
    """An earlier clean() script as a node: (the node's text, notes), or None when it is not one.

    Only the exact adapter that GRUVE wrote is recognised, by the same reader that Studio's
    form for it used. The node does what clean() did: one system prompt, the words between
    <transcript> tags as the one user turn, and the tags taken off the answer.
    """
    parsed = _old_cleaner(text)
    if not parsed:
        return None
    details, _, call = parsed
    prompt = next(item.value for item in call.keywords if item.arg == "prompt")
    if isinstance(prompt, ast.Call) and ast.unparse(prompt.func) == "instructions":
        file = prompt.args[1].value if len(prompt.args) == 2 else "system-prompt.md"
    else:
        file = Path(name).with_suffix(".md").name
    given = {key: details[key] for key in ("effort", "tier", "thinking") if details.get(key)}
    endpoint, model, settings, dropped = _target("Model", (details["provider"], details["model"]), given)
    notes = list(dropped)
    for key, variable in (details.get("overrides") or {}).items():
        notes.append(f"{key} no longer follows the environment variable {variable}. It is written in the call")
    return _cleaner(text, endpoint=f"endpoints.{endpoint}", model=model, settings=settings, system=f"prompt({calls._written(file)})",
                    names=("endpoints", "prompt")), notes


# The cleaner that earlier versions supplied for Codex and xAI: a program of its own that ran a
# command for a token and posted by hand. Its settings are constants at the top. These are its
# functions, to tell a copy from a program that only started as one.
_PROGRAM = '''
def token():
    return subprocess.run(TOKEN_COMMAND, capture_output=True, text=True, check=True, timeout=30).stdout.strip()


def post(body, stream):
    request = urllib.request.Request(URL, json.dumps(body).encode(), {
        'Authorization': f'Bearer {token()}',
        'Content-Type': 'application/json',
        'Accept': 'text/event-stream' if stream else 'application/json',
    })
    return urllib.request.urlopen(request, timeout=TIMEOUT)


def responses(transcript):
    body = {'model': MODEL, 'instructions': PROMPT, 'stream': True, 'store': False,
            'input': [{'role': 'user', 'content': [{'type': 'input_text', 'text': transcript}]}]}
    if REASONING_EFFORT:
        body['reasoning'] = {'effort': REASONING_EFFORT}
    if SERVICE_TIER:
        body['service_tier'] = SERVICE_TIER
    text = []
    with post(body, stream=True) as response:
        for line in response:
            if not line.startswith(b'data:'):
                continue
            try:
                event = json.loads(line[5:])
            except ValueError:
                continue
            if event.get('type') == 'response.output_text.delta':
                text.append(event['delta'])
            elif event.get('type') in ('response.failed', 'error'):
                raise RuntimeError(json.dumps(event)[:500])
    return ''.join(text)


def chat(transcript):
    body = {'model': MODEL, 'messages': [{'role': 'system', 'content': PROMPT}, {'role': 'user', 'content': transcript}]}
    with post(body, stream=False) as response:
        return json.load(response)['choices'][0]['message']['content']


def main():
    raw = sys.stdin.read().strip()
    if not raw:
        return 1
    cleaned = (responses if API == 'responses' else chat)(f'<transcript>\\n{raw}\\n</transcript>').strip()
    cleaned = cleaned.removeprefix('<transcript>').removesuffix('</transcript>').strip()
    if not cleaned:
        return 1
    sys.stdout.write(cleaned)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
'''
_CONSTANTS = ("API", "URL", "MODEL", "REASONING_EFFORT", "SERVICE_TIER", "TOKEN_COMMAND", "TIMEOUT", "PROMPT")
_READ_PROMPT = "(Path(__file__).resolve().parent / 'system-prompt.md').read_text()"
_KNOWN = {("responses", "https://chatgpt.com/backend-api/codex/responses", ("npi", "token", "openai-codex")): "CODEX_RESPONSES",
          ("chat", "https://api.x.ai/v1/chat/completions", ("npi", "token", "xai-oauth")): "XAI_COMPLETIONS"}


def _without_tier(tree):
    """The supplied program before it knew a service tier: the same statements without those two lines."""
    for node in ast.walk(tree):
        if isinstance(node, ast.FunctionDef):
            node.body = [stmt for stmt in node.body if not (isinstance(stmt, ast.If) and ast.unparse(stmt.test) == "SERVICE_TIER")]
    return tree


def convert_program(text, name, folder=None):
    """A copy of the earlier Codex or xAI cleaner as a node: (the node's text, notes). None when it is not one.

    It is a copy when every function is the supplied one, statement for statement. Only the
    constants at the top, the comments and the docstring may differ. Raises Unrecognised with
    what is its own when the file has those constants but other steps.
    """
    if not isinstance(text, str) or "TOKEN_COMMAND" not in text or "urllib.request" not in text or "gruve" in text:
        return None
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return None
    constants, rest = {}, []
    for stmt in tree.body[int(ast.get_docstring(tree) is not None):]:
        if isinstance(stmt, (ast.Import, ast.ImportFrom)):
            continue
        if (isinstance(stmt, ast.Assign) and len(stmt.targets) == 1 and isinstance(stmt.targets[0], ast.Name)
                and stmt.targets[0].id in _CONSTANTS):
            constants[stmt.targets[0].id] = stmt.value
        else:
            rest.append(stmt)
    if not {"URL", "MODEL", "TOKEN_COMMAND", "PROMPT"} <= constants.keys():
        return None
    # From here on it is one of these programs, or was one. Say what is different instead of staying silent.
    supplied = ast.parse(_PROGRAM)
    wanted = {ast.unparse(supplied), ast.unparse(_without_tier(ast.parse(_PROGRAM)))}
    if ast.unparse(ast.Module(rest, [])) not in wanted:
        known = {stmt.name: {ast.unparse(stmt), ast.unparse(_without_tier(ast.Module([stmt], [])))}
                 for stmt in supplied.body if isinstance(stmt, ast.FunctionDef)}
        mine = {stmt.name: ast.unparse(stmt) for stmt in rest if isinstance(stmt, ast.FunctionDef)}
        own = [f"{key}()" for key, value in mine.items() if value not in known.get(key, ())]
        raise Unrecognised("it started as the supplied cleaner and has steps of its own since"
                           + (f": {', '.join(own)}" if own else "") + ". It keeps running as a script. To move it by hand, "
                           "send with an endpoint and keep those steps as plain functions")
    try:
        values = {key: ast.literal_eval(value) for key, value in constants.items() if key != "PROMPT"}
    except ValueError:
        raise Unrecognised("a setting at its top is computed, so it cannot be read") from None
    api, url, model, command = values.get("API", "chat"), values["URL"], values["MODEL"], values["TOKEN_COMMAND"]
    if (api not in ("responses", "chat") or not all(isinstance(item, str) and item for item in (url, model))
            or not isinstance(command, (list, tuple)) or not command or not all(isinstance(item, str) for item in command)):
        raise Unrecognised("a setting at its top has a value this converter does not know")
    notes, names, definitions = [], [], ""
    constant = _KNOWN.get((api, url, tuple(command)))
    if constant:
        endpoint, target = f"endpoints.{constant}", calls.TEXT[constant]
        names.append("endpoints")
    else:
        kind = "ResponsesEndpoint" if api == "responses" else "CompletionsEndpoint"
        from . import endpoints as blocks
        endpoint, target = "CLEANER", getattr(blocks, kind)("CLEANER", url)
        names += [kind, "TokenCommand"]
        definitions = f"\nCLEANER = {kind}(\"CLEANER\", {calls._written(url)}, TokenCommand({tuple(command)!r}))"
        notes.append(f"its address is none of GRUVE's, so the file builds its own {kind}")
    settings = {}
    # The earlier program sent effort and tier only with the Responses protocol.
    for key, value in (("effort", values.get("REASONING_EFFORT")), ("tier", values.get("SERVICE_TIER"))):
        if not value or api != "responses":
            continue
        try:
            member = calls.SETTINGS[key](value)
        except ValueError:
            member = None
        if member is None or member not in target.takes(key):
            raise Unrecognised(f"{key} {value!r} is not a setting {target.name} takes")
        settings[key] = member
    extra = []
    if values.get("TIMEOUT", 60) != 60:
        extra.append(f"timeout={values['TIMEOUT']!r}")
    prompt = constants["PROMPT"]
    beside = (folder / "system-prompt.md") if folder else None
    if ast.unparse(prompt) == _READ_PROMPT:
        system = 'prompt("system-prompt.md")'
        names.append("prompt")
    elif isinstance(prompt, ast.Constant) and isinstance(prompt.value, str):
        try:
            same = beside is not None and beside.read_text(encoding="utf-8").strip() == prompt.value.strip()
        except (OSError, UnicodeError):
            same = False
        if same:
            system = 'prompt("system-prompt.md")'
            names.append("prompt")
            notes.append("the prompt was written in the file and is the same text as system-prompt.md, which is now read")
        else:
            system = "PROMPT"
            definitions = f"\nPROMPT = {ast.get_source_segment(text, prompt)}\n" + definitions.lstrip("\n") * bool(definitions)
            definitions = "\n" + definitions.strip("\n")
            if beside is not None and os.path.lexists(beside):
                notes.append("the prompt is written in the file. system-prompt.md beside it has another text and is not read")
    else:
        raise Unrecognised("its prompt is computed, so it cannot be read")
    where = "the prompt in this file" if system == "PROMPT" else "system-prompt.md beside this file"
    return _cleaner(text, endpoint=endpoint, model=model, settings=settings, system=system, names=names,
                    definitions=definitions, extra=extra,
                    doc=f"{model} on {target.name}. Edit {where} to change the instructions."), notes


def convert_function(text):
    """A file that only has transform(text) as a node: (the new text, notes). None when it is not one.

    The function is renamed to process wherever the file names it, and gets `str` as the type
    it takes and returns when it names none.
    """
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return None
    functions = {stmt.name: stmt for stmt in tree.body if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef))}
    if "process" in functions or "transform" not in functions:
        return None
    function = functions["transform"]
    arguments = function.args
    if (isinstance(function, ast.AsyncFunctionDef) or len(arguments.posonlyargs + arguments.args) != 1 or arguments.vararg
            or arguments.kwarg or arguments.kwonlyargs or function.decorator_list):
        raise Unrecognised("its transform function is not a plain function of the text")
    offsets, raw = calls._offsets(text), text.encode()
    edits = []
    line = offsets[function.lineno - 1]
    at = raw.index(b"transform", line + function.col_offset)
    edits.append((at, at + len(b"transform"), "process"))
    said = (arguments.posonlyargs + arguments.args)[0]
    if said.annotation is None:
        end = calls.span(text, said, offsets)[1]
        edits.append((end, end, ": str"))
    if function.returns is None:
        close = raw.rindex(b")", line, calls.span(text, function.body[0], offsets)[0])
        edits.append((close + 1, close + 1, " -> str"))
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and node.id == "transform":
            edits.append((*calls.span(text, node, offsets), "process"))
    for start, end, new in sorted(edits, reverse=True):
        raw = raw[:start] + new.encode() + raw[end:]
    return raw.decode(), []


@dataclass(frozen=True)
class Change:
    """What happens to one Python file. `text` is None when it is left alone, and `why` says why."""
    root: Path
    path: Path
    text: str | None = None
    why: str = ""
    notes: tuple = ()
    graph: str | None = None    # The graph written beside an earlier script, which becomes its node.
    stamp: tuple | None = None
    script: bool = False        # It stays an executable step, because its folder runs it as one.

    def describe(self, root=None):
        name = self.path.relative_to(root or self.root)
        if self.text is None:
            return f"{name} · left as it is: {self.why}"
        line = (f"{name} · becomes a node, with {ENTRY} beside it to run it" if self.graph
                else f"{name} · rewritten: transform is now called process" if self.notes == ("transform",)
                else f"{name} · rewritten with endpoints and a Conversation. It stays a step that runs as a script" if self.script
                else f"{name} · rewritten with endpoints and a Conversation" if "Conversation" in self.text
                else f"{name} · rewritten: Value is now called Transcript")
        return line + "".join(f"\n    note: {note}" for note in self.notes if note != "transform")

    __str__ = describe


def _script_graph(name):
    binding = "".join(c if c.isalnum() else "_" for c in Path(name).stem).strip("_") or "node"
    if binding[0].isdigit() or binding in ("said", "deliver", "process"):
        binding = "step_" + binding
    return (f"#!/usr/bin/env python3\nfrom gruve.post import graph, node, paste, run, source\n\nsaid = source()\n"
            f"{binding} = node({name!r}, said)\ndeliver = paste({binding})\nprocess = graph()\n\n"
            'if __name__ == "__main__":\n    run(process)\n')


def _is_node(text):
    try:
        return any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name == "process" for n in ast.parse(text).body)
    except (SyntaxError, ValueError, RecursionError):
        return False


def _called(root, skip=()):
    """Every file that some file in the library names in node("..."), apart from the files in `skip`."""
    from .files import references
    found = set()
    for base, dirs, names in os.walk(root, followlinks=False):
        dirs[:] = [d for d in dirs if not d.startswith(".") and d != "__pycache__"]
        for name in names:
            if name.endswith(".py") and Path(base) / name not in skip:
                with suppress(OSError, ValueError, UnicodeError):
                    text = (Path(base) / name).read_text(encoding="utf-8")
                    found.update(Path(os.path.abspath(Path(base) / ref.path)) for ref in references(text) if ref.kind == "node")
    return found


def review(home):
    """What would happen to each Python file that is old or is no node. Only reads.

    A file already in the new style is not listed.
    """
    root = home.presets
    if not root.is_dir():
        return []
    disk.check_root(home)
    changes, called = [], _called(root)
    for base, dirs, names in os.walk(root, followlinks=False):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d != "__pycache__")
        folder = Path(base)
        for name in sorted(names):
            path = folder / name
            if not name.endswith(".py") or name.startswith(".") or path.is_symlink() or name == ENTRY or name.endswith(OLD):
                continue
            try:
                text, stamp = path.read_text(encoding="utf-8"), _stamp(path)
            except (OSError, ValueError, UnicodeError) as error:
                changes.append(Change(root, path, why=f"it cannot be read ({error})"))
                continue
            try:
                made = convert_script(text, name) or convert_program(text, name, folder)
                if made is not None:
                    # A cleaner alone in its folder becomes a graph folder. Anywhere else it stays the step it was.
                    if folder == root:
                        changes.append(Change(root, path, why="it lies loose in the library. The folder step comes first"))
                        continue
                    others = [p for p in _programs(folder) if p != name]
                    stays = (f"its folder already has a {ENTRY}" if os.path.lexists(folder / ENTRY)
                             else "its folder has a step list, and it stays one step of that list" if chain.has_manifest(folder)
                             else f"its folder also runs the program {others[0]}" if others else "")
                    if stays and executable(path):
                        changes.append(Change(root, path, made[0], notes=(*made[1], stays), stamp=stamp, script=True))
                    elif stays:
                        changes.append(Change(root, path, made[0], notes=tuple(made[1]), stamp=stamp))
                    else:
                        changes.append(Change(root, path, made[0], notes=tuple(made[1]), graph=_script_graph(name), stamp=stamp))
                elif (made := convert_node(text)) is not None:
                    changes.append(Change(root, path, made[0], notes=tuple(made[1]), stamp=stamp))
                elif (path in called or not executable(path)) and (made := convert_function(text)) is not None:
                    changes.append(Change(root, path, made[0], notes=("transform",), stamp=stamp, script=executable(path)))
                elif executable(path) and not _is_node(text):
                    changes.append(Change(root, path, why="it is a program of its own, without a process function. "
                                                          "It keeps running as a script"))
            except Unrecognised as reason:
                changes.append(Change(root, path, why=str(reason)))
    return changes


def rewrite(home, changes):
    """Write exactly the reviewed changes, or none of them. Returns the folder that keeps the earlier files."""
    changes = list(changes)
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True):
        if review(home) != changes:
            raise ValueError("The library changed since this review was made. Review it again.")
        todo = [change for change in changes if change.text is not None]
        if not todo:
            return None
        kept = home.presets / KEPT / time.strftime("%Y%m%d-%H%M%S")
        done = []
        try:
            for change in todo:
                copy = kept / change.path.relative_to(home.presets)
                copy.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
                copy.write_bytes(change.path.read_bytes())
                copy.chmod(0o600)
                done.append(change)
                disk_files.save(change.path, change.text)
                if change.script:
                    change.path.chmod(0o700)
                if change.graph is not None:
                    # A folder has one executable, its graph. The earlier script is now the node it calls.
                    entry = change.path.with_name(ENTRY)
                    disk_files.save(entry, change.graph)
                    entry.chmod(0o700)
            return kept
        except BaseException:
            for change in done:
                with suppress(OSError):
                    copy = kept / change.path.relative_to(home.presets)
                    disk_files.save(change.path, copy.read_text(encoding="utf-8"))
                    if change.graph is not None or change.script:
                        change.path.chmod(0o700)
                        change.path.with_name(ENTRY).unlink(missing_ok=True)
            raise
