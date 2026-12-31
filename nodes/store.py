"""Open and save a graph with its layout. A post-processor and a node of your own are the same to the editor.

`main.graph.coco` is the graph, `main.graph.py` beside it is what runs, and `.main.graph.layout.json`
remembers where the boxes are.
"""
from __future__ import annotations

from dataclasses import dataclass, field
import json
from math import isfinite
from pathlib import Path

from . import code, mine
from .build import REGISTRY, loosely
from .graph import Graph, resolve
from .spec import NodeProblem

ENTRY = "main.graph.coco"


@dataclass
class Document:
    """One graph that is open in the editor."""
    path: Path
    graph: Graph
    specs: dict
    places: dict = field(default_factory=dict)
    text: str = ""  # What is on disk.

    @property
    def entry(self):
        return self.path.name == ENTRY

    @property
    def title(self):
        return self.path.parent.name if self.entry else self.graph.name


def catalogue() -> dict:
    """Every kind of node there is, by the name it has in the code."""
    return {**REGISTRY, **{spec.id: spec for spec in mine.everything()[0]}}


def is_visual(folder) -> bool:
    return (Path(folder) / ENTRY).is_file()


def users(presets, name) -> list[str]:
    """The post-processors that have this node of yours in their graph."""
    found = []
    for path in sorted(Path(presets).glob(f"*/{ENTRY}")):
        try:
            first = next((row for row in path.read_text(encoding="utf-8").splitlines() if row.startswith(code.MINE)), "")
        except (OSError, UnicodeDecodeError):
            continue
        if name in first.removeprefix(code.MINE).split(", "):
            found.append(path.parent.name)
    return found


def layout_path(path):
    return path.with_name(f".{path.stem}.layout.json")


def open_graph(path) -> Document:
    path = Path(path)
    text = path.read_text(encoding="utf-8")
    ready = path.with_suffix(".py")
    python = ready.read_text(encoding="utf-8") if ready.is_file() else ""
    if code.stamp(python) != code.digest(text):  # Somebody edited the text. What it says now is what counts.
        from .compiler import compiled
        python = compiled(text, path.name, entry=path.name == ENTRY)
    with loosely():  # A node that is gone is drawn as gone. The rest of the graph is still here.
        flow = code.load(python, path)
    return Document(path, flow.graph, catalogue() | flow.specs, places(path), text)


def places(path) -> dict:
    try:
        raw = json.loads(layout_path(path).read_text(encoding="utf-8"))
        return {name: (float(x), float(y)) for name, (x, y) in raw.items() if isfinite(x) and isfinite(y)}
    except (OSError, ValueError, TypeError, AttributeError):
        return {}


def source(doc) -> str:
    return code.write(doc.graph, doc.specs)


def python(doc) -> str:
    """The compiled graph as it is now, saved or not."""
    from .compiler import compiled
    return compiled(source(doc), doc.path.name, entry=doc.entry)


def save(doc) -> Path:
    """Write the graph, what it compiles to, and the layout. The old files stay when anything is wrong."""
    with loosely(any(doc.specs[kind].lost for kind in doc.graph.kinds(doc.specs) if kind in doc.specs)):
        return _save(doc)


def _save(doc):
    if doc.entry:
        text, made = source(doc), python(doc)
        again = code.load(made, doc.path)
        if not code.same(doc.graph, again.graph):
            raise NodeProblem("This graph did not read back as it was drawn, so it was not saved.")
        doc.path.parent.mkdir(parents=True, exist_ok=True)
        mine.put(doc.path, text)
        mine.put(doc.path.with_suffix(".py"), made, 0o700)
    else:
        doc.path = mine.save(doc.graph, doc.specs)
        text = doc.path.read_text(encoding="utf-8")
    doc.text = text
    save_layout(doc)
    return doc.path


def save_layout(doc):
    if doc.path.parent.is_dir():
        mine.put(layout_path(doc.path), json.dumps({name: [round(x, 1), round(y, 1)] for name, (x, y) in doc.places.items()}))


def create(presets, name) -> Document:
    """A new post-processor: a folder with a graph that only has its input."""
    folder = Path(presets) / name
    if not name or name.startswith(".") or "/" in name or folder.exists():
        raise NodeProblem(f"{name or 'That'} cannot be the name. " + ("It is taken." if name and folder.exists() else "Choose another."))
    doc = Document(folder / ENTRY, Graph(), catalogue())
    save(doc)
    return doc


def create_node(name) -> Document:
    """A new node of your own, with one input. It is written when it is saved."""
    from .graph import Param, check_name
    check_name(name, taken=catalogue())
    return Document(mine.folder() / f"{name}.coco", Graph(name, params=(Param("text"),)), catalogue())


def problems(doc) -> dict:
    return resolve(doc.graph, doc.specs).problems
