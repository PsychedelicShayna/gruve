"""Static references used both when a file moves and when a take pins its scripts."""
from __future__ import annotations

import ast
from dataclasses import dataclass
from functools import lru_cache
import hashlib
import os
from pathlib import Path
import stat

from ..shape.filters import source_files
from ..shape.filters.stages import ENTRY, Program, is_graph
from . import signature, syntax
from .transcript import NodeError


@dataclass(frozen=True)
class Reference:
    path: str
    kind: str
    start: int
    end: int
    callee: str


def bindings(tree):
    """Direct imports safe to offer as editable GRUVE calls, including aliases.

    Prefer missing a dynamic link to rewriting a different Python function that
    happens to be called prompt, node, instructions or Model.
    """
    exports = {
        "gruve.post": ("node", "prompt", "Model", "DecisionModel", "graph", "ask", "respond", "score", "rank", "judge"),
        "gruve.post.diagram": ("node", "graph"),
        "gruve.post.models": ("prompt", "Model", "DecisionModel", "ask", "respond", "score", "rank", "judge"),
        "gruve.shape.filters.cleanup": ("instructions",),
    }
    imports = {a for stmt in tree.body if isinstance(stmt, ast.ImportFrom) and not stmt.level
               for a in stmt.names if a.name in exports.get(stmt.module, ())}
    names = {}
    for item in imports:
        key = item.asname or item.name
        names[key] = item.name if key not in names else None
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and isinstance(node.ctx, (ast.Store, ast.Del)):
            names.pop(node.id, None)
        elif isinstance(node, ast.arg):
            names.pop(node.arg, None)
        elif isinstance(node, ast.alias) and node not in imports:
            if node.name == "*":
                return {}
            names.pop(node.asname or node.name.split(".")[0], None)
        elif isinstance(node, (ast.ClassDef, ast.AsyncFunctionDef, ast.FunctionDef,
                               ast.ExceptHandler, ast.MatchAs, ast.MatchStar)):
            names.pop(node.name, None)
    return {key: value for key, value in names.items() if value}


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
        if name == "instructions" and isinstance(arg, ast.Name) and arg.id == "__file__":
            if len(call.args) == 1 and not call.keywords:
                name, arg, value = "local", call, "system-prompt.md"
            elif len(call.args) == 2 and isinstance(call.args[1], ast.Constant):
                name, arg, value = "prompt", call.args[1], call.args[1].value
            else:
                continue
        elif name in ("node", "prompt") and isinstance(arg, ast.Constant):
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
    names = bindings(tree)
    graph = any(isinstance(n, ast.Assign) and isinstance(n.value, ast.Call)
                and isinstance(n.value.func, ast.Name) and names.get(n.value.func.id) == "graph"
                and any(isinstance(t, ast.Name) and t.id == "process" for t in n.targets) for n in tree.body)
    if graph:
        syntax.read(text).diagram.validate(runnable=True)
    functions = {n.name for n in tree.body if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))}
    if not graph and not functions.intersection(("process", "transform")):
        raise NodeError(f"{path.name} needs a function: def process(said: Transcript) -> Transcript:")
    if not graph and "process" in functions and (problem := signature.read(text).problem):
        raise NodeError(f"{path.name}: {problem}")
    models = set()
    known = {"LUNA": "OpenAI", "LUNA_DECISIONS": "OpenAI", "HAIKU": "Anthropic", "JEV": "OpenRouter"}
    for expr in ast.walk(tree):
        if isinstance(expr, ast.Name) and expr.id in known:
            models.add(known[expr.id])
        if (isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name)
                and names.get(expr.func.id) in ("Model", "DecisionModel")):
            provider = next((k.value for k in expr.keywords if k.arg == "provider"), expr.args[0] if expr.args else None)
            if isinstance(provider, ast.Constant) and type(provider.value) is str and provider.value in (
                    "openai", "anthropic", "openrouter"):
                models.add({"openai": "OpenAI", "anthropic": "Anthropic", "openrouter": "OpenRouter"}[provider.value])
    if info := source_files.model_info(text):
        models.add({"openai": "OpenAI", "anthropic": "Anthropic"}.get(info["provider"], info["provider"]))
    refs = [(ref.path, ref.kind == "node") for ref in references(text)]
    if source_files.paired_prompt(text):
        refs.append((path.with_suffix(".md").name, False))
    return tuple(refs), tuple(sorted(models)), graph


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
        dependencies, names, graph = (describe_text(path, drafts[path]) if path in drafts else describe(path, stamp))
        providers.update(names)
        if graph and ancestors and not is_graph(path):
            raise ValueError(f"{path.name} is a graph. A node can call another graph only as "
                             f"its folder’s {ENTRY}.")
        for child, code in dependencies:
            visit(path.parent / child, (*ancestors, path), code)
        return graph

    graph = visit(entry, ())
    return files, providers, graph


def validate_edits(root, entry, drafts):
    """Reject unresolved or invalid links before any file identities change."""
    _inspect(root, entry, drafts)


def source_bundle(root, entry):
    """The same literal dependency set as dictation, with source read at those revisions."""
    stamps, _, _ = _inspect(root, entry, {})
    if any(path.suffix not in (".py", ".md", ".txt") for path in stamps):
        raise ValueError("This post-processor also uses other file types. Copy those files separately.")
    return {p: source_files.read(p, expected=s) for p, s in stamps.items()}, stamps


def program(root, entry):
    """Pin all statically addressed files, including nested graphs and shared prompts."""
    root = Path(root).resolve(strict=True)
    entry = checked(root, entry)
    files, providers, graph = _inspect(root, entry, {})
    revision = hashlib.sha256(repr(sorted(files.items())).encode()).hexdigest()
    return Program(entry, root, revision, tuple(sorted(providers)), graph)
