"""File-backed documents for the native Studio. No second serialized graph."""
from __future__ import annotations

import ast
from dataclasses import dataclass, field, replace
import os
from pathlib import Path
import re

from ..shape.filters import source_files, stages
from . import library, syntax
from .diagram import Diagram, Wire
from .files import checked, identity, references

EXAMPLES = Path(__file__).parent.resolve() / "examples"
DEMOS = {
    "reading-card": ("Reading card",
                     "The lighthouse archive. Who drew the harbor? Check the blue notebook. Was it built in winter?"),
    "inbox": ("Inbox", "Return the book tomorrow. The endpaper is hand drawn. Bring a pencil next week."),
}
NEW_FUNCTION = '''from gruve.post import Value


def process(value: Value) -> Value:
    """Change this function, then try it on a phrase."""
    return value.map(str.strip)
'''
STARTER = '''from gruve.post import Value


def process(value: Value) -> Value:
    return value.map(lambda text: " ".join(text.split()))
'''
NEW_SCORE = '''from gruve.post import DecisionModel, Value, score


async def process(value: Value) -> Value:
    model = DecisionModel("openai", "gpt-6-luna")
    result = await score(model, value.text or "", question="Is the speaker asking a question?")
    return value.with_data(question=result["question"])
'''
NEW_MODEL = '''from gruve.post import Model, Value, ask


async def process(value: Value) -> Value:
    """Polish wording without changing meaning."""
    model = Model("openai", "gpt-6-luna", effort="low", tier="priority")
    text = await ask(model, value.text or "", instructions="Fix spelling. Return only the corrected text.")
    return value.with_text(text)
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
        return self.owner or self.path.name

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
    """An older selection can name a directory. Never give that directory a fictitious source."""
    file = checked(root, root / name)
    if entry := stages.post_entry(file):
        from ..shape.filters import chain
        if chain.has_manifest(file):
            raise ValueError("A Python post-processor cannot also have a step manifest.")
        return checked(root, entry)
    steps = stages.preset_stages(file)
    if len(steps) != 1 or not isinstance(steps[0], Path):
        raise ValueError("This selection has several steps or no single entry file.")
    return checked(root, steps[0])


def from_processor(root, name):
    if not name:
        return Document(unique(root, "untitled", ".post.py"), initial(), None)
    file = direct_file(root, name)
    doc = open_file(root, file)
    doc.owner = name
    return doc


def owner_of(root, path):
    """Only show Apply for a file that is itself the complete runnable selection."""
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


def race_files():
    """A writable example. Both requests, the shared policy and the wiring are visible."""
    entry = syntax.HEADER + """said = source()
luna = node("luna.py", said)
haiku = node("haiku.py", said)
deliver = paste(luna, haiku, when="race")
process = graph()
""" + syntax.FOOTER

    def candidate(settings):
        return f'''from gruve.post import Model, ask, prompt

async def process(v):
    model = {settings}
    text = await ask(model, v.text, instructions=prompt("clean.md"))
    return v.with_text(text).with_data(editor=model.name)
'''

    return {
        "main.post.py": entry,
        "luna.py": candidate('Model("openai", "gpt-6-luna", tier="priority")'),
        "haiku.py": candidate('Model("anthropic", "claude-haiku-5-5")'),
        "clean.md": ("Clean up this dictated text. Fix punctuation and clear recognition errors. "
                     "Preserve the speaker’s meaning and tone. Return only the edited text.\n"),
    }


def make_folder(home, name, *, source=STARTER, race=False):
    """Publish an entire new folder at once. Only its main.post.py is executable."""
    import tempfile
    from ..shape.filters import chain
    from ..shape.filters.library import rename
    from .files import validate_edits
    if race:
        sources = race_files()
    else:
        base = syntax.read(initial())
        diagram, _ = insert(base.diagram, "edit.py", "said")
        sources = {"main.post.py": base.write(diagram), "edit.py": source}
    root = home.presets
    with chain.lock(home, timeout=.5):
        folder = library.destination(root, root, name)
        with tempfile.TemporaryDirectory(dir=root, prefix=".studio-") as temp:
            scratch = Path(temp)/"files"
            scratch.mkdir(mode=0o700)
            for filename, content in sources.items():
                path = scratch/filename
                path.write_text(content, encoding="utf-8")
                path.chmod(0o700 if filename == "main.post.py" else 0o600)
            validate_edits(scratch, scratch/"main.post.py", {})
            rename(scratch, folder)
    return from_processor(root, folder.name)


def make_processor(home, name, *, use=None, folder=None, source=STARTER):
    """Create the entry last. The recorder can never observe it without its function."""
    root = home.presets
    stem = name.removesuffix(".post.py").removesuffix(".py")
    if not stem or stem.endswith(".post"):
        raise ValueError("Choose a name without the .post ending.")
    entry = library.destination(root, root, stem + ".post.py")
    changes = {}
    if use is None:
        function = library.destination(root, folder or root, stem + ".py")
        changes[function] = (source, None)
    else:
        function = checked(root, use)
        if function.suffix != ".py" or not callable_source(source_files.read(function)):
            raise ValueError("Choose a Python file with process(value) or transform(text).")
    base = syntax.read(initial())
    diagram, key = insert(base.diagram, str(function.relative_to(root)), "said")
    changes[entry] = (base.write(diagram), None)
    library.save_many(home, changes, entry=entry)
    doc = open_file(root, entry)
    doc.focus = key
    doc.owner = entry.name
    return doc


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
    import shutil
    import tempfile
    from ..shape.filters import chain
    from ..shape.filters.library import rename
    root = home.presets
    if example not in DEMOS:
        raise ValueError("Choose a built-in example.")
    original = syntax.read((EXAMPLES / (example + ".post.py")).read_text())
    diagram = original.diagram
    with chain.lock(home, timeout=.5):
        folder = library.destination(root, root, name)
        main = library.destination(root, root, name + ".post.py")
        with tempfile.TemporaryDirectory(dir=root, prefix=".studio-") as temp:
            scratch = Path(temp)
            shutil.copytree(EXAMPLES / example, scratch / "scripts", ignore=shutil.ignore_patterns("__pycache__"))
            for part in (scratch / "scripts").glob("*.py"):
                part.chmod(0o600)
            for b in diagram.boxes:
                if b.path:
                    diagram = diagram.change(replace(b, path=name + "/" + Path(b.path).name))
            file = scratch / "main"
            file.write_text(original.write(diagram))
            file.chmod(0o700)
            rename(scratch / "scripts", folder)
            try:
                rename(file, main)
            except BaseException:
                rename(folder, scratch / "scripts")
                raise
    return main
