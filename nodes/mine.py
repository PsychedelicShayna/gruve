"""Your own nodes: a folder with one file per node, next to the presets.

    from gruve.nodes.mine import tidy

- `tidy.coco` is a node made of nodes. Studio draws it. `tidy.py` beside it is what runs.
- `count.py` without a .coco file is a node written in Python: one function called `count`.

A node can use other nodes from this folder, to any depth, but not itself.
"""
from __future__ import annotations

from dataclasses import dataclass, replace
import os
from pathlib import Path
import tempfile

from . import code
from .build import Flow, Lost, Node, lenient, loosely
from .graph import Graph, check_name
from .spec import NodeProblem, Spec, describe

# What a file that is not a node right now can raise.
FAULTS = (NodeProblem, OSError, ValueError, SyntaxError, NameError, TypeError, AttributeError, ImportError)

_folder: Path | None = None
_loaded: dict[Path, tuple] = {}
_opening: list[Path] = []
_held = False


def use(folder):
    """Say where the nodes are. The worker and the editor do this before they open a graph."""
    global _folder, _held
    _folder, _held = Path(folder), False
    _loaded.clear()


def hold():
    """Stay with the nodes that are loaded now. A recording runs what was checked, whatever happens to the files."""
    global _held
    _held = True


def folder() -> Path:
    if _folder is not None:
        return _folder
    config = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    return config / "gruve/nodes"


def __getattr__(name):
    if name.startswith("_"):
        raise AttributeError(name)
    if not lenient.get():
        return find(name)
    with loosely(False):  # Only the graph that is being opened. What is inside its nodes has to be right.
        try:
            return find(name)
        except FAULTS as error:
            return Lost(name, str(error), folder() / f"{name}.coco")


def _stamp(*paths):
    return tuple((info.st_mtime_ns, info.st_size, info.st_ino) if (info := _stat(path)) else None for path in paths)


def _stat(path):
    try:
        return path.stat()
    except FileNotFoundError:
        return None


def find(name) -> Node:
    """The node with this name. Read again when its file, or a node inside it, has changed."""
    source, python = folder() / f"{name}.coco", folder() / f"{name}.py"
    if _held and source in _loaded:
        return _loaded[source][1]
    if source in _opening:
        raise NodeProblem(f"{name} contains itself: " + " → ".join(path.stem for path in (*_opening[_opening.index(source):], source)) + ".")
    stamp = _stamp(source, python)
    known = _loaded.get(source)
    if known and known[0] == stamp and all(find(inner) is made for inner, made in known[2].items()):
        return known[1]
    if stamp == (None, None):
        raise NodeProblem(f"There is no node named {name} in {folder()}.")
    _opening.append(source)
    try:
        made = _flow(source, python) if stamp[0] else _python(python)
    finally:
        _opening.pop()
    inside = {kind: spec.owner for kind, spec in made.specs.items() if spec.path is not None} if isinstance(made, Flow) else {}
    _loaded[source] = stamp, made, inside
    return made


def _flow(source, python):
    text = source.read_text(encoding="utf-8")
    ready = python.read_text(encoding="utf-8") if python.is_file() else ""
    if code.stamp(ready) != code.digest(text):  # Edited by hand since it was compiled.
        from .compiler import compiled
        ready = compiled(text, source.name)
    made = code.load(ready, source, trusted=True)
    if made.graph.name != source.stem:
        raise NodeProblem(f"{source.name} defines {made.graph.name}. The file and the function have one name.")
    made.spec = replace(made.spec, path=source, source=definition(text), owner=made)
    return made


def _python(path):
    scope = {"__name__": f"gruve_node_{path.stem}", "__file__": str(path)}
    try:
        exec(compile(path.read_bytes(), str(path), "exec", dont_inherit=True), scope)
    except SyntaxError as error:
        raise NodeProblem(f"{path.name}, line {error.lineno}: {error.msg}.") from None
    function = scope.get(path.stem)
    if isinstance(function, Node):
        function = function.spec.run
    if not callable(function):
        raise NodeProblem(f"{path.name} needs a function called {path.stem}.")
    made = Node(describe(function, path=path))
    made.spec = replace(made.spec, source=path.read_text(encoding="utf-8").strip(), owner=made)
    return made


def definition(text):
    """The part of a file that says what the node does: from `def` on."""
    return text[text.index("def "):].strip() if "def " in text else text.strip()


@dataclass(frozen=True)
class Broken:
    """A file that is not a node right now, with the sentence that says why."""
    name: str
    path: Path
    reason: str


def everything() -> tuple[list[Spec], list[Broken]]:
    """Every node in the folder, by name, and every file that does not work."""
    names = sorted({path.stem for path in folder().glob("*") if path.suffix in (".coco", ".py") and not path.name.startswith((".", "_"))}) \
        if folder().is_dir() else []
    good, bad = [], []
    for name in names:
        try:
            good.append(find(name).spec)
        except FAULTS as error:
            path = next(path for path in (folder() / f"{name}.coco", folder() / f"{name}.py") if path.exists())
            bad.append(Broken(name, path, str(error)))
    return good, bad


def known(name) -> Node:
    """A node by its name, built in or your own."""
    from .build import NODES
    return NODES.get(name) or find(name)


def users(name) -> list[str]:
    """Your nodes that have this one inside."""
    found = []
    for spec in everything()[0]:
        if spec.flow is not None and name in spec.flow.specs:
            found.append(spec.id)
    return found


def uses(flow, found=None) -> dict[str, Path]:
    """Every file of yours that this graph needs, at any depth."""
    found = {} if found is None else found
    for spec in flow.specs.values():
        if spec.path is not None and spec.id not in found:
            found[spec.id] = spec.path
            if spec.flow is not None:
                uses(spec.flow, found)
    return found


def save(graph: Graph, specs) -> Path:
    """Write a node into the folder, compiled. Refuses one that would contain itself."""
    from .build import REGISTRY
    from .compiler import compiled
    check_name(graph.name, taken=REGISTRY)
    used = {kind: specs[kind] for kind in graph.kinds(specs) if kind in specs}  # `specs` may hold the whole library.
    inside = uses(type("Used", (), {"specs": used}))
    if graph.name in inside:
        raise NodeProblem(f"{graph.name} contains itself. Take it out of its own graph.")
    path = folder() / f"{graph.name}.coco"
    text = code.write(graph, specs)
    python = compiled(text, path.name)
    code.load(python, path)  # Prove that it opens again before the old one is replaced.
    folder().mkdir(parents=True, exist_ok=True)
    put(path, text)
    put(path.with_suffix(".py"), python)
    return path


def put(path, text, mode=0o600):
    """Replace a file in one step."""
    handle, name = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.")
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as file:
            file.write(text)
        os.chmod(name, mode)
        os.replace(name, path)
    except BaseException:
        os.unlink(name)
        raise
