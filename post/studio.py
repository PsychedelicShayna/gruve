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
from .files import checked, identity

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
    adapter: str = ""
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
    def name(self):
        return self.adapter if self.adapter and not self.dirty else self.path.name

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
        self.original, self.adapter = self.source, ""


def open_file(root, path, *, readonly=False):
    file = checked(root, path)
    stamp = identity(file)
    text = source_files.read(file, expected=stamp)
    return Document(file, text, stamp, readonly=readonly or file.suffix not in (".py", ".md", ".txt"))


def from_processor(root, name):
    """Expose a compatible old executable as a linked, unsaved graph. Leave its owner intact."""
    if not name:
        return Document(unique(root, "untitled", ".post.py"), initial(), None)
    file = checked(root, root / name)
    if file.name.endswith(".post.py") and file.is_file():
        return open_file(root, file)
    paths = stages.preset_stages(file)
    graph = syntax.read(syntax.create()).diagram
    previous = "said"
    if not paths:
        raise ValueError("This folder has no executable steps. Open a file or create a graph.")
    for path in paths:
        if not isinstance(path, Path) or path.suffix != ".py":
            raise ValueError("This post-processor has its own steps. Open its files or use Step settings.")
        script = open_file(root, path)
        if not callable_source(script.source):
            raise ValueError(f"{path.name} runs as a standalone script. Open it in Files.")
        graph, previous = graph.add(str(path.relative_to(root)), previous)
    graph, _ = graph.add(origin=previous, kind="paste")
    dest = unique(root, file.stem, ".post.py")
    return Document(dest, syntax.create(graph), None, adapter=name)


def insert(diagram: Diagram, path, parent, *, kind="node"):
    """Splice into a single delivery wire, otherwise add another branch."""
    after = []
    if parent is not None:
        if diagram.names[parent].kind == "paste":
            destination = diagram.names[parent]
            if len(destination.wires) != 1:
                raise ValueError("Choose the output that should feed the new node.")
            parent = destination.wires[0].name
        after = diagram.consumers(parent)
    result, key = diagram.add(path, parent, kind=kind)
    if kind == "node" and len(after) == 1 and after[0].kind == "paste" and len(after[0].wires) == 1:
        dest = after[0]
        result = result.change(replace(result.names[key], wires=dest.wires))
        result = result.with_wires(dest.name, (Wire(key),))
    return result, key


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
