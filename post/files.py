"""Static references used both when a file moves and when a take pins its scripts."""
from __future__ import annotations

import ast
from dataclasses import dataclass
from enum import Enum
from functools import lru_cache
import hashlib
import os
from pathlib import Path
import stat

from ..shape.filters import source_files
from ..shape.filters.stages import DRAWING, ENTRY, LAYOUT, Program, is_graph
from . import calls, signature, syntax
from .transcript import NodeError


@dataclass(frozen=True)
class Reference:
    path: str
    kind: str
    start: int
    end: int
    callee: str


@dataclass(frozen=True)
class Compiled:
    """What a Python file made from a graph says about itself."""
    digest: str              # Of the graph that it was made from.
    nodes: tuple[str, ...]   # The nodes of the user's own that it uses.


def bindings(tree):
    """Direct imports safe to offer as editable GRUVE calls, including aliases.

    Prefer missing a dynamic link to rewriting a different Python function that
    happens to be called prompt or node.
    """
    return calls.bound(tree, {
        "gruve.post": ("node", "prompt", "graph"),
        "gruve.post.diagram": ("node", "graph"),
        "gruve.post.prompts": ("prompt",),
    })


def references(text):
    """Spans are UTF-8 bytes, the coordinate system of Python's AST."""
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return ()
    names = bindings(tree)
    offsets = [0]
    for line in text.splitlines(keepends=True):
        offsets.append(offsets[-1] + len(line.encode()))
    result = []
    for call in ast.walk(tree):
        if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Name) or not call.args:
            continue
        name = names.get(call.func.id)
        arg = call.args[0]
        if name in ("node", "prompt") and isinstance(arg, ast.Constant):
            value = arg.value
        else:
            continue
        if isinstance(value, str):
            result.append(Reference(value, name, offsets[arg.lineno-1] + arg.col_offset,
                                    offsets[arg.end_lineno-1] + arg.end_col_offset, call.func.id))
    return tuple(result)


def checked(root, path, *, exists=True):
    """Restrict the editor to regular paths in the library, including new destinations."""
    root = Path(root).absolute()
    path = Path(os.path.abspath(path))
    if not path.is_relative_to(root) or path == root or path.resolve(strict=exists) != path:
        raise ValueError("Use a file or folder inside the post-processor library, without links.")
    if any(part.startswith(".") or part == "__pycache__" for part in path.relative_to(root).parts):
        raise ValueError("Use a visible name in the library.")
    return path


def identity(path):
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise ValueError("Choose an ordinary file without links.")
    return source_files.identity(info)


@lru_cache(maxsize=1024)
def describe(path, stamp):
    """Remember names and dependency paths only. Do not cache program or prompt text."""
    return describe_text(path, source_files.read(path, expected=stamp))


def describe_text(path, text):
    try:
        tree = ast.parse(text)
    except SyntaxError as error:
        raise ValueError(f"{path.name}, line {error.lineno} · {error.msg}") from None
    if (made := compiled(text, tree)) and is_graph(path):
        return ((DRAWING, False),), tuple(sorted(companies(tree))), True, made
    names = bindings(tree)
    graph = any(isinstance(n, ast.Assign) and isinstance(n.value, ast.Call)
                and isinstance(n.value.func, ast.Name) and names.get(n.value.func.id) == "graph"
                and any(isinstance(t, ast.Name) and t.id == "process" for t in n.targets) for n in tree.body)
    if graph:
        syntax.read(text).diagram.validate(runnable=True)
    functions = {n.name for n in tree.body if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
    if not graph and not "process" in functions:
        raise NodeError(f"{path.name} needs a function: def process(said: Transcript) -> Transcript:")
    if not graph and "process" in functions and (problem := signature.read(text).problem):
        raise NodeError(f"{path.name}: {problem}")
    models = calls.companies(tree)
    if info := source_files.model_info(text):
        models.add({"openai": "OpenAI", "anthropic": "Anthropic"}.get(info["provider"], info["provider"]))
    refs = [(ref.path, ref.kind == "node") for ref in references(text)]
    if source_files.paired_prompt(text):
        refs.append((path.with_suffix(".md").name, False))
    return tuple(refs), tuple(sorted(models)), graph, None


def compiled(text, tree):
    """The stamp and the nodes of a file that was compiled from a graph, or None for any other file."""
    if "# Compiled from " not in text:
        return None
    from ..nodes.code import stamp
    digest = stamp(text)
    return Compiled(digest, own_imports(tree)) if digest else None


def own_imports(tree):
    return tuple(sorted({item.name for node in ast.walk(tree) if isinstance(node, ast.ImportFrom)
                         and node.module == "gruve.nodes.mine" and not node.level for item in node.names}))


def companies(tree):
    """Who a graph can contact: every provider that it names, and the usual one of a node that names none."""
    from ..nodes.build import NODES
    from ..nodes.prelude import CHOICES
    kinds, named = {kind.__name__: kind for kind in CHOICES}, []
    for node in ast.walk(tree):
        if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) and node.value.id in kinds:
            named.append(kinds[node.value.id].__members__.get(node.attr))
        elif isinstance(node, ast.Call):
            given = {item.arg for item in node.keywords}
            # `ask$(judge=...)` is compiled to a call that has the node as its first argument.
            for item in (node.func, *node.args[:1]):
                if isinstance(item, ast.Name) and item.id in NODES:
                    named += [field.default for field in NODES[item.id].spec.fields if field.name not in given]
    return calls.companies(tree) | {calls.COMPANIES[item.value] for item in named
                                    if isinstance(item, Enum) and item.value in calls.COMPANIES}


def own_nodes(folder, names):
    """The files of these nodes and of the nodes inside them, with the companies they name. Runs none of them."""
    from ..nodes.code import digest, stamp
    files, providers, todo, seen = {}, set(), list(names), set()

    def text(path):
        files[path] = identity(checked(folder, path))
        return source_files.read(path, expected=files[path])

    while todo:
        name = todo.pop()
        if name in seen:
            continue
        seen.add(name)
        drawing, python = folder / f"{name}.coco", folder / f"{name}.py"
        drawn = os.path.lexists(drawing)
        if not drawn and not os.path.lexists(python):
            raise NodeError(f"There is no node named {name} in {folder}.")
        source = text(python) if os.path.lexists(python) else ""
        if drawn and stamp(source) != digest(text(drawing)):
            raise edited(drawing)
        try:
            tree = ast.parse(source)
        except SyntaxError as error:
            raise NodeError(f"{python.name}, line {error.lineno} · {error.msg}") from None
        providers |= companies(tree)
        todo.extend(own_imports(tree))
    return files, providers


def edited(path):
    return NodeError(f"{path.name} was edited after it was compiled. Open it in Studio and save it.")


def _inspect(root, entry, drafts):
    """Walk the same literal links for a test of staged edits and a recording."""
    files, expanded, providers = {}, set(), set()

    def visit(path, ancestors, python=True):
        path = Path(os.path.abspath(path))
        path = checked(root, path, exists=path not in drafts)
        if path in ancestors or len(ancestors) > 32:
            raise ValueError(f"Recursive reference or too many levels at {path.name}.")
        stamp = files.setdefault(path, None if path in drafts else identity(path))
        if len(files) > 1024:
            raise ValueError("Too many referenced files.")
        if not python or path in expanded:
            return
        if path.suffix != ".py":
            raise ValueError("Choose a Python file for this node.")
        expanded.add(path)
        dependencies, names, graph, made = (describe_text(path, drafts[path]) if path in drafts else describe(path, stamp))
        providers.update(names)
        if graph and ancestors and not is_graph(path):
            raise ValueError(f"{path.name} is a graph. A node can call another graph only as "
                             f"its folder’s {ENTRY}.")
        if made:
            if ancestors:
                raise NodeError(f"{path.parent.name} was made with the new nodes. An earlier graph cannot call it.")
            drawing = path.with_name(DRAWING)
            if drawing not in drafts and not os.path.lexists(drawing):
                raise NodeError(f"{DRAWING} is missing from {path.parent.name}. {ENTRY} was compiled from it.")
        for child, code in dependencies:
            visit(path.parent / child, (*ancestors, path), code)
        if made:
            from ..nodes.code import digest
            text = drafts[drawing] if drawing in drafts else source_files.read(drawing, expected=files[drawing])
            if digest(text) != made.digest:
                raise edited(drawing)
            # The user's own nodes are next to the library. This is the only folder outside it.
            found, names = own_nodes(root.parent / "nodes", made.nodes)
            files.update(found)
            providers.update(names)
        elif not ancestors and is_graph(path) and os.path.lexists(path.with_name(DRAWING)):
            raise edited(path.with_name(DRAWING))
        return graph

    graph = visit(entry, ())
    return files, providers, graph


def validate_edits(root, entry, drafts):
    """Reject unresolved or invalid links before any file identities change."""
    _inspect(root, entry, drafts)


def source_bundle(root, entry):
    """The same literal dependency set as dictation, with source read at those revisions.

    A visual graph brings its layout. The user's own nodes stay where they are, and a copy uses the same ones.
    """
    stamps, _, _ = _inspect(root, entry, {})
    layout = Path(entry).with_name(LAYOUT)
    if layout.with_name(DRAWING) in stamps and layout.is_file():
        stamps[layout] = identity(layout)
    inside = {path: stamp for path, stamp in stamps.items() if path.is_relative_to(root)}
    if any(path.suffix not in (".py", ".md", ".txt") and path.name not in (DRAWING, LAYOUT) for path in inside):
        raise ValueError("This post-processor also uses other file types. Copy those files separately.")
    return {p: source_files.read(p, expected=s) for p, s in inside.items()}, stamps


def program(root, entry):
    """Pin all statically addressed files, including nested graphs and shared prompts."""
    root = Path(root).resolve(strict=True)
    entry = checked(root, entry)
    files, providers, graph = _inspect(root, entry, {})
    revision = hashlib.sha256(repr(sorted(files.items())).encode()).hexdigest()
    return Program(entry, root, revision, tuple(sorted(providers)), graph)
