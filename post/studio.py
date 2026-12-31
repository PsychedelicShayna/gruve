"""File-backed documents for the native Studio. No second serialized graph."""
from __future__ import annotations

import ast
from dataclasses import dataclass, field, replace
import os
from pathlib import Path
import re

from ..shape.filters import chain, source_files, stages
from . import library, syntax
from .diagram import Diagram, Wire
from .files import ENTRY, checked, identity, is_graph, references, source_bundle

EXAMPLES = Path(__file__).parent.resolve() / "examples"
DEMOS = {
    "reading-card": ("Reading card",
                     "The lighthouse archive. Who drew the harbor? Check the blue notebook. Was it built in winter?"),
    "inbox": ("Inbox", "Return the book tomorrow. The endpaper is hand drawn. Bring a pencil next week."),
}
NEW_FUNCTION = '''from gruve.post import Transcript


def process(said: Transcript) -> Transcript:
    \"\"\"Change this function, then try it on a phrase.\"\"\"
    return said.map(str.strip)
'''
STARTER = '''from gruve.post import Transcript


def process(said: Transcript) -> Transcript:
    return said.map(lambda text: " ".join(text.split()))
'''
NEW_SCORE = '''from gruve.post import Transcript, endpoints, judges


async def process(said: Transcript) -> Transcript:
    \"\"\"Keep the words. Add the probability that they are a question.\"\"\"
    question = await judges.ask(endpoints.OPENAI_DECISIONS, "Is the speaker asking a question?",
                                said.text or "", model="gpt-6-luna")
    return said.with_data(question=question)
'''
NEW_MODEL = '''from gruve.post import Conversation, Effort, Tier, Transcript, endpoints


async def process(said: Transcript) -> Transcript:
    \"\"\"One system prompt, one user turn, and the model's reply becomes the text.\"\"\"
    chat = Conversation(system="Fix spelling. Return only the corrected text.")
    chat.append_user(said.text or "")
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW, tier=Tier.PRIORITY)
    return said.with_text(reply.text)
'''
MODEL_PROMPT = "Fix spelling. Preserve meaning and voice. Return only the corrected text.\n"
MODEL_WITH_PROMPT = '''from gruve.post import Conversation, Effort, Tier, Transcript, endpoints, prompt


async def process(said: Transcript) -> Transcript:
    \"\"\"The instructions are in system-prompt.md. One user turn, and the reply becomes the text.\"\"\"
    chat = Conversation(system=prompt("system-prompt.md"))
    chat.append_user(said.text or "")
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW, tier=Tier.PRIORITY)
    return said.with_text(reply.text)
'''

def initial():
    return syntax.create(syntax.read(syntax.create()).diagram.add(origin="said", kind="paste")[0])


def unique(folder, stem, extension):
    path = folder / (stem + extension)
    number = 1
    while os.path.lexists(path):
        number += 1
        path = folder / f"{stem}-{number}{extension}"
    return path


def callable_source(text):
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return False
    if any(isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef)) and n.name in ("process", "transform")
           for n in tree.body):
        return True
    try:
        syntax.read(text)
        return True
    except ValueError:
        return False


@dataclass
class Document:
    path: Path
    source: str
    stamp: tuple | None
    original: str = field(init=False)
    owner: str = ""
    readonly: bool = False
    focus: object = None
    positions: dict = field(default_factory=dict)
    past: list = field(default_factory=list)
    future: list = field(default_factory=list)
    graph: bool = field(init=False)
    cursor: tuple = (0, 0)

    def __post_init__(self):
        self.original = self.source
        try:
            syntax.read(self.source)
        except ValueError:
            self.graph = False
        else:
            self.graph = True

    @property
    def dirty(self):
        return not self.readonly and self.original != self.source

    @property
    def pending(self):
        return self.stamp is None and not self.readonly

    @property
    def outdated(self):
        return not (self.dirty or self.pending or self.readonly) and identity(self.path) != self.stamp

    @property
    def name(self):
        """What the user calls this. Every graph has the same filename, so its folder names it."""
        return self.owner or (self.path.parent.name if is_graph(self.path) else self.path.name)

    @property
    def python(self):
        return self.path.suffix == ".py"

    def snapshot(self):
        return self.source, self.positions.copy(), self.focus

    def edit(self, source, *, focus=None, positions=None):
        if self.readonly:
            raise ValueError("Make your own copy to change this example.")
        if source == self.source:
            return
        if self.graph:
            self.future.clear()
            self.past = [*self.past[-79:], self.snapshot()]
        self.source, self.focus = source, focus
        if positions is not None:
            self.positions = positions

    def undo(self, *, redo=False):
        previous, following = (self.future, self.past) if redo else (self.past, self.future)
        if previous:
            following.append(self.snapshot())
            self.source, self.positions, self.focus = previous.pop()

    def save(self, home):
        if self.readonly:
            raise ValueError("Make a copy first.")
        self.stamp = library.save(home, self.path, self.source, self.stamp)
        self.original = self.source


def open_file(root, path, *, readonly=False):
    file = checked(root, path)
    stamp = identity(file)
    text = source_files.read(file, expected=stamp)
    return Document(file, text, stamp, readonly=readonly or file.suffix not in (".py", ".md", ".txt"))


def direct_file(root, name):
    """The one file a selection runs: a folder’s graph, or the only script of a script preset."""
    file = checked(root, root / name)
    if entry := stages.post_entry(file):
        return checked(root, entry)
    steps = stages.preset_stages(file)
    if len(steps) != 1 or not isinstance(steps[0], Path):
        raise ValueError("This selection has several steps or no single entry file.")
    return checked(root, steps[0])


def from_processor(root, name):
    if not name:
        # Nothing exists on disk until the first save, which creates the folder with its graph.
        return Document(unique(root, "untitled", "") / ENTRY, initial(), None)
    file = direct_file(root, name)
    doc = open_file(root, file)
    doc.owner = name
    return doc


def owner_of(root, path):
    """Only show Apply for a file that is itself the complete runnable selection."""
    if is_graph(path):
        try:
            return str(checked(root, path).parent.relative_to(root)) if stages.post_entry(path.parent) else ""
        except (OSError, ValueError):
            return ""
    name = path.relative_to(root).parts[0]
    try:
        if path.parent == root and not os.access(path, os.X_OK):
            return ""
        return name if direct_file(root, name) == path else ""
    except (OSError, ValueError):
        return ""


def linked_paths(doc, *, testing=None):
    if not doc.python:
        return ()
    paths = [Path(os.path.abspath(doc.path.parent / item.path)) for item in references(doc.source)]
    if source_files.paired_prompt(doc.source):
        prompt = doc.path.with_suffix(".md")
        if testing and prompt in testing and testing[prompt].dirty:
            raise ValueError(f"Save {prompt.name} before running. {doc.path.name} reads it directly from disk.")
        paths.append(prompt)
    return tuple(dict.fromkeys(paths))


def related(root, doc, opened, *, testing=False):
    """Find linked drafts, including those behind an unopened saved graph."""
    dirty = {path: d for path, d in opened.items() if d is not doc and d.dirty}
    if not dirty or not doc.path.is_relative_to(root):
        return [doc]
    # A shared prompt might be read through prompt() on one path and directly
    # from disk on another. Check both paths before accepting a test run.
    drafts = opened if testing else None
    result, seen, todo = [doc], {doc.path}, list(linked_paths(doc, testing=drafts))
    while todo and (dirty or testing):
        path = todo.pop()
        if path in seen:
            continue
        seen.add(path)
        if len(seen) > 1024:
            raise ValueError("Too many linked files to collect the drafts.")
        if item := dirty.pop(path, None):
            result.append(item)
        if path.suffix == ".py":
            try:
                item = opened.get(path)
                if not item or item.outdated:
                    item = open_file(root, path)
            except (OSError, ValueError):
                continue
            todo.extend(linked_paths(item, testing=drafts))
    return result


def race_files(fallback=None):
    """A writable example. Both requests, the shared policy and the wiring are visible."""
    if fallback is not None and (type(fallback) not in (int, float) or not .05 <= fallback <= 60):
        raise ValueError("Choose a delay between 0.05 and 60 seconds.")
    entry = syntax.HEADER + """said = source()
luna = node("luna.py", said)
haiku = node("haiku.py", said)
"""
    if fallback is None:
        entry += 'deliver = paste(luna, haiku, when="race")\n'
    else:
        entry += 'original = node("original.py", said)\n'
        entry += 'deliver = paste(luna, haiku, original, when="race")\n'
    entry += "process = graph()\n" + syntax.FOOTER

    def candidate(imports, call):
        return f'''from gruve.post import Conversation, {imports}Transcript, endpoints, prompt


async def process(said: Transcript) -> Transcript:
    \"\"\"One candidate of the race. The graph pastes whichever candidate answers first.\"\"\"
    chat = Conversation(system=prompt("clean.md"))
    chat.append_user(said.text or "")
    reply = await {call}
    return said.with_text(reply.text).with_data(editor=reply.model)
'''

    sources = {
        ENTRY: entry,
        "luna.py": candidate("Tier, ", 'endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", tier=Tier.PRIORITY)'),
        "haiku.py": candidate("", 'endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5")'),
        "clean.md": ("Clean up this dictated text. Fix punctuation and clear recognition errors. "
                     "Preserve the speaker’s meaning and tone. Return only the edited text.\n"),
    }
    if fallback is not None:
        sources["original.py"] = f'''import asyncio

from gruve.post import Transcript


async def process(said: Transcript) -> Transcript:
    \"\"\"Let the original words through if no model returns usable text in time.\"\"\"
    await asyncio.sleep({fallback!r})
    return said.with_data(editor="original")
'''
    return sources


def project_folder(root, parent, name):
    """Where a new post-processor of this name would live. The folder must not exist yet."""
    return library.destination(root, parent, name)


def make_processor(home, name, *, use=None, folder=None, source=STARTER, race=False, fallback=None):
    """Keep each new entry, its function and optional instructions together."""
    root = home.presets
    group = project_folder(root, folder or root, name)
    entry = group / ENTRY
    if race:
        library.publish(home, group, entry, {group / key: text for key, text in race_files(fallback).items()})
        doc = from_processor(root, owner_of(root, entry))
        doc.focus = "luna"
        return doc
    changes = {}
    if use is None:
        function = group / "edit.py"
        if source in (NEW_MODEL, MODEL_WITH_PROMPT):
            source = MODEL_WITH_PROMPT
            changes[group / "system-prompt.md"] = MODEL_PROMPT
        elif source_files.paired_prompt(source):
            changes[function.with_suffix(".md")] = MODEL_PROMPT
        changes[function] = source
    else:
        function = checked(root, use)
        if function.suffix != ".py" or not callable_source(source_files.read(function)):
            raise ValueError("Choose a Python file with a process function or transform(text).")
    base = syntax.read(initial())
    diagram, key = insert(base.diagram, os.path.relpath(function, group), "said")
    changes[entry] = base.write(diagram)
    library.publish(home, group, entry, changes)
    doc = open_file(root, entry)
    doc.focus = key
    doc.owner = owner_of(root, entry)
    return doc


def duplicate_processor(home, owner, name):
    """Give a graph or a single-file cleanup its own saved functions and prompts."""
    root = home.presets
    old = direct_file(root, owner)
    if old.suffix != ".py":
        raise ValueError("Choose a Python post-processor with one entry file.")
    group = project_folder(root, root, name)
    entry = group / ENTRY
    sources, stamps = source_bundle(root, old)
    live = library.live_editing(root / owner)
    if live:
        manifest = chain.manifest(root / owner)
        stamps = {**stamps, manifest: identity(manifest)}
    targets = {}
    for path in sources:
        if path == old and is_graph(old):
            target = entry
        elif path.is_relative_to(old.parent):
            target = group / path.relative_to(old.parent)
        else:
            target = group / "shared" / path.relative_to(root)
        if target in targets.values():
            raise ValueError("Two linked files would share a name. Rename one first.")
        targets[path] = target
    copies = {}
    for path, text in sources.items():
        target = targets[path]
        if path.suffix == ".py":
            raw = text.encode()
            for ref in sorted(references(text), key=lambda r: r.start, reverse=True):
                asset = targets[Path(os.path.abspath(path.parent / ref.path))]
                link = os.path.relpath(asset, target.parent)
                # Make the filename in older instructions(__file__) calls explicit.
                literal = f"{ref.callee}(__file__, {link!r})" if ref.kind == "local" else repr(link)
                raw = raw[:ref.start] + literal.encode() + raw[ref.end:]
            text = raw.decode()
        copies[target] = text
    if targets[old] != entry:
        base = syntax.read(initial())
        diagram, _ = insert(base.diagram, targets[old].name, "said")
        copies[entry] = base.write(diagram)
    library.publish(home, group, entry, copies, originals=stamps, live=live)
    return group.name


def insertion_point(diagram, parent):
    """Resolve an unambiguous wire before prompting for or creating a file."""
    if parent is None:
        targets = [b.name for b in diagram.boxes if b.kind == "paste" and len(b.wires) == 1]
        parent = targets[0] if len(targets) == 1 else next(b.name for b in diagram.boxes if b.kind == "source")
    if isinstance(parent, tuple):
        return parent
    node = diagram.names[parent]
    if node.kind == "paste":
        if len(node.wires) != 1:
            raise ValueError("Select the wire to edit before adding a node here.")
        return node.name, 0
    edges = [(b.name, i) for b in diagram.consumers(parent)
             for i, w in enumerate(b.wires) if w.name == parent]
    if len(edges) > 1:
        raise ValueError("Select a wire to insert here, or add a branch.")
    return edges[0] if edges else parent


def insert(diagram: Diagram, path, parent):
    """Splice into one chosen wire, preserving the output port and the input order."""
    point = insertion_point(diagram, parent)
    if isinstance(point, str):
        return diagram.add(path, point)
    target, index = point
    destination = diagram.names[target]
    wire = destination.wires[index]
    result, key = diagram.add(path, wire.name)
    result = result.change(replace(result.names[key], wires=(wire,)))
    wires = list(destination.wires)
    wires[index] = Wire(key)
    return result.with_wires(target, wires), key


def remove_node(diagram, key):
    """Join the two ends of a simple chain. Never guess across a fan-in or named output."""
    node = diagram.names[key]
    users = diagram.consumers(key)
    if node.kind != "node" or len(node.wires) != 1 or len(users) != 1:
        return diagram.remove(key)
    child, = users
    if sum(w.name == key for w in child.wires) != 1 or any(w.port for w in child.wires if w.name == key):
        return diagram.remove(key)
    wires = tuple(node.wires[0] if w.name == key else w for w in child.wires)
    if len(set(wires)) < len(wires):
        return diagram.remove(key)
    return diagram.change(replace(child, wires=wires)).remove(key)


def example_copy(home, name, example="reading-card"):
    """Install an editable copy only when requested. The supplied example stays read-only."""
    if not re.fullmatch(r"[\w -]+", name):
        raise ValueError("Use a name with letters, numbers, spaces or dashes.")
    root = home.presets
    if example not in DEMOS:
        raise ValueError("Choose a built-in example.")
    folder = project_folder(root, root, name)
    main = folder / ENTRY
    source = EXAMPLES / example
    contents = {folder / p.relative_to(source): p.read_text() for p in sorted(source.rglob("*"))
                if p.is_file() and not any(part.startswith(".") or part == "__pycache__"
                                           for part in p.relative_to(source).parts)}
    library.publish(home, folder, main, contents)
    return main


def example_entry(example):
    """The read-only graph of a supplied example."""
    if example not in DEMOS:
        raise ValueError("Choose a built-in example.")
    return EXAMPLES / example / ENTRY
