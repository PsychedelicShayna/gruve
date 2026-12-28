"""How the files of a folder name each other: imports, and the paths of prompts and notes.

When a file moves or a function gets another name, these places have to follow. Every function here gives
edits (start, end, new text) for one text, so that a file and an open editor can take the same change.
"""
import ast
import re

from . import reader

READS_FILES = {"prompt": 0, "append": 1}  # Functions of the library, and which argument of theirs is a path.


def apply(text, edits):
    pieces, last = [], 0
    for start, end, new in sorted(edits):
        pieces += [text[last:start], new]
        last = end
    return "".join([*pieces, text[last:]])


def make_dotted(path):
    """`shared/text.py` as an import names it: shared.text"""
    return path.removesuffix(".py").removesuffix("/__init__").replace("/", ".")


def move_path(path, moves):
    """Where a path is after `moves`, {old: new} of files and folders, or None if it stays."""
    for old, new in moves.items():
        if path == old:
            return new
        if path.startswith(old + "/"):
            return new + path[len(old):]
    return None


def _move_module(dotted, moves):
    for old, new in moves.items():
        old, new = make_dotted(old), make_dotted(new)
        if dotted == old or dotted.startswith(old + "."):
            return new + dotted[len(old):]
    return None


# Names -------------------------------------------------------------------------------------


def _find_bound(function):
    """The names that belong to a function itself."""
    arguments = function.args
    bound = {one.arg for one in (*arguments.posonlyargs, *arguments.args, *arguments.kwonlyargs, arguments.vararg,
                                 arguments.kwarg) if one}
    waiting, outside = [*function.body] if isinstance(function.body, list) else [], set()
    while waiting:
        part = waiting.pop()
        if isinstance(part, ast.Name) and isinstance(part.ctx, ast.Store):
            bound.add(part.id)
        elif isinstance(part, ast.alias):
            bound.add(part.asname or part.name.partition(".")[0])
        elif isinstance(part, ast.ExceptHandler) and part.name:
            bound.add(part.name)
        elif isinstance(part, ast.Global):
            outside.update(part.names)
        if isinstance(part, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            bound.add(part.name)
            waiting += part.decorator_list
        elif not isinstance(part, ast.Lambda):
            waiting += ast.iter_child_nodes(part)
    return bound - outside


def find_global_uses(tree, name):
    """Every place that means this name of the file itself, and not one of a function."""
    def search(node):
        if isinstance(node, ast.Name):
            if node.id == name:
                yield node
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            around = [*getattr(node, "decorator_list", ()), *node.args.defaults, *filter(None, node.args.kw_defaults),
                      *filter(None, (one.annotation for one in ast.walk(node.args) if isinstance(one, ast.arg))),
                      *filter(None, [getattr(node, "returns", None)])]
            body = node.body if isinstance(node.body, list) else [node.body]
            for part in [*around, *(body if name not in _find_bound(node) else [])]:
                yield from search(part)
        elif isinstance(node, (ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
            yield from (one for one in reader.find_free_names(node) if one.id == name)
        else:
            for part in ast.iter_child_nodes(node):
                yield from search(part)
    return list(search(tree))


def _find_chains(tree, dotted):
    """Every `shared.text` that is written as an expression."""
    head, *rest = dotted.split(".")
    parents = {part.value: part for part in ast.walk(tree) if isinstance(part, ast.Attribute)}
    for node in find_global_uses(tree, head):
        for name in rest:
            node = parents.get(node)
            if not node or node.attr != name:
                break
        else:
            yield node, parents.get(node)


# Moves -------------------------------------------------------------------------------------


def find_package(path, node):
    """What `from ..text import x` means from the root of the folder."""
    parts = path.split("/")[:-1]
    parts = parts[:len(parts) - (node.level - 1)] if node.level else []
    return ".".join([*parts, *filter(None, [node.module])])


def _follow_from(node, lines, path, moves, has_moved):
    old = find_package(path, node)
    new = _move_module(old, moves) or old
    start, end = lines.span(node)
    match = re.match(r"from\s*(\.*(?:\s*[\w.]+)?)\s*import\b", lines.text[start:end])
    if match and (new != old or node.level and has_moved):
        yield start + match.start(1), start + match.end(1), new
    leaving = []
    for alias in node.names:
        moved = _move_module(f"{old}.{alias.name}" if old else alias.name, moves)
        parent, _, leaf = (moved or "").rpartition(".")
        if moved and parent == new and leaf != alias.name:  # from shared import text
            yield (*lines.span(alias), f"{leaf} as {alias.asname or alias.name}")
        elif moved and parent != new:
            leaving.append((alias, parent, leaf))
    if leaving:
        staying = [lines.cut(alias) for alias in node.names if alias not in [one for one, _, _ in leaving]]
        said = [f"from {new} import {', '.join(staying)}"] if staying else []
        for alias, parent, leaf in leaving:
            local = alias.asname or alias.name
            name = leaf if leaf == local else f"{leaf} as {local}"
            said.append(f"from {parent} import {name}" if parent else f"import {name}")
        indent = " " * node.col_offset
        yield start, end, f"\n{indent}".join(said)


def follow_moves(module, path, moves):
    """The edits for a file at `path` after files moved. `moves` is {old path: new path}, also of folders."""
    lines, tree, edits = module.lines, module.tree, []
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom):
            found = [*_follow_from(node, lines, path, moves, move_path(path, moves) is not None)]
            whole = [edit for edit in found if edit[:2] == lines.span(node)]
            edits += whole or found
        elif isinstance(node, ast.Import):
            for alias in node.names:
                new = _move_module(alias.name, moves)
                if new:
                    edits.append((*lines.span(alias), new + (f" as {alias.asname}" if alias.asname else "")))
                    if not alias.asname:
                        edits += [(*lines.span(use), new) for use, _ in _find_chains(tree, alias.name)]
        elif isinstance(node, ast.Call):
            for constant in _find_paths(node):
                new = move_path(constant.value, moves)
                if new:
                    edits.append((*lines.span(constant), repr(new) if '"' in new else f'"{new}"'))
    return [*dict.fromkeys(edits)]


def _find_paths(call, names=READS_FILES):
    name = call.func.id if isinstance(call.func, ast.Name) else getattr(call.func, "attr", "")
    if name not in names:
        return
    index = READS_FILES[name]
    given = [*call.args[index:index + 1], *(one.value for one in call.keywords if one.arg == "path")]
    for one in given:
        if isinstance(one, ast.Constant) and isinstance(one.value, str):
            yield one


def find_prompts(node):
    """The files whose text one node of a graph takes, by prompt("tidy.md") as the node itself or in its settings."""
    given = [one.code for one in node.arguments if node.title == "prompt" and one.key in (0, "path")]
    for code in filter(None, (node.code, *(one.code for one in node.arguments))):
        given += [text for call in ast.walk(code) if isinstance(call, ast.Call)
                  and getattr(call.func, "id", "") == "prompt" for text in _find_paths(call)]
    return [one.value for one in given if isinstance(one, ast.Constant) and isinstance(one.value, str) and one.value]


def find_paths(module, names=READS_FILES):
    """The files that prompt() and append(), or only one of them, name in a file."""
    return [constant.value for node in ast.walk(module.tree) if isinstance(node, ast.Call)
            for constant in _find_paths(node, names)]


def find_imports(module, path):
    """The files of the folder that a file may import. Whether they exist is another question."""
    for node in ast.walk(module.tree):
        names = []
        if isinstance(node, ast.Import):
            names = [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom):
            package = find_package(path, node)
            names = [package, *(f"{package}.{alias.name}" for alias in node.names)]
        yield from (name.strip(".").replace(".", "/") + ".py" for name in names)


# Functions ---------------------------------------------------------------------------------


def rename_function(module, path, home, old, new):
    """The edits for a file at `path` when a function of the file `home` is renamed."""
    lines, tree, edits, dotted = module.lines, module.tree, [], make_dotted(home)
    if path == home:
        for part in tree.body:
            if isinstance(part, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) and part.name == old:
                start, end = lines.span(part)
                match = re.match(r"(?:async\s+def|def|class)\s+(\w+)", lines.text[start:end])
                edits.append((start + match.start(1), start + match.end(1), new))
        return edits + [(*lines.span(use), new) for use in find_global_uses(tree, old)]
    is_free = new not in module.functions and new not in module.imports and new not in module.constants
    for node in ast.walk(tree):
        if isinstance(node, ast.ImportFrom) and find_package(path, node) == dotted:
            for alias in node.names:
                if alias.name != old:
                    continue
                if alias.asname or not is_free:
                    edits.append((*lines.span(alias), f"{new} as {alias.asname or old}"))
                else:
                    edits.append((*lines.span(alias), new))
                    edits += [(*lines.span(use), new) for use in find_global_uses(tree, old)]
        elif isinstance(node, (ast.ImportFrom, ast.Import)):
            for alias in node.names:
                full = alias.name if isinstance(node, ast.Import) else f"{find_package(path, node)}.{alias.name}"
                if full.removeprefix(".") == dotted:
                    local = alias.asname or alias.name
                    for _, parent in _find_chains(tree, local):
                        if parent is not None and parent.attr == old:
                            end = lines.span(parent)[1]
                            edits.append((end - len(old), end, new))
    return [*dict.fromkeys(edits)]


def find_uses(module, path, home, name=None):
    """The lines, from 1, of a file that use another file, or one function of it."""
    if name:
        edits = rename_function(module, path, home, name, name + "_")
        if path == home:
            edits = edits[1:]  # The first one is where it is defined.
    else:
        edits = [] if path == home else follow_moves(module, path, {home: "_moved_" + home.replace("/", "_")})
    return sorted({module.lines.find_line(start) for start, _, _ in edits})
