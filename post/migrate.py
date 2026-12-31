"""Convert a library from the earlier `.post.py` graph names. Runs only when asked.

Earlier versions recognised a graph by its ending and accepted three shapes.
Now a graph is always <folder>/main.graph.py and the folder is what you select:

    X.post.py          ->  X/main.graph.py   (X is created, or joined if it only
                                              holds this graph's own files)
    F/name.post.py     ->  F/name/main.graph.py
    F/main.post.py     ->  F/main.graph.py

plan() only reads. apply() does every move, rewrites the links between files and
repoints the active selection as one change, or changes nothing.
"""
from __future__ import annotations

from contextlib import ExitStack
from dataclasses import dataclass
import os
from pathlib import Path

from ..core.files import executable
from ..shape.filters import chain, library as disk, source_files
from . import library
from .files import ENTRY, references

OLD = ".post.py"


@dataclass(frozen=True)
class Move:
    source: Path
    target: Path
    stamp: tuple
    joins: bool = False    # The folder exists already and the graph moves into it.
    active: bool = False   # The active selection is this graph and follows it.
    conflict: str = ""     # Why this one cannot be converted. apply() refuses the whole plan.

    def describe(self, root):
        line = f"{self.source.relative_to(root)} → {self.target.relative_to(root)}"
        if self.conflict:
            return f"{line} · cannot convert: {self.conflict}"
        notes = [note for note, on in (("into the existing folder", self.joins),
                                       ("stays selected for dictation", self.active)) if on]
        return f"{line} · {', '.join(notes)}" if notes else line


def _target(path):
    stem = path.name.removesuffix(OLD)
    return path.with_name(ENTRY) if stem == "main" else path.parent / stem / ENTRY


def _found(root):
    """Ordinary files with the old ending, without following links."""
    for base, dirs, names in os.walk(root, followlinks=False):
        dirs[:] = sorted(d for d in dirs if not d.startswith(".") and d != "__pycache__")
        for name in sorted(names):
            path = Path(base) / name
            if name.endswith(OLD) and name != OLD and not name.startswith(".") and not path.is_symlink():
                yield path


def _obstacle(root, path, target, text):
    """Name what a person has to sort out first. Never guess which file should give way."""
    folder = target.parent
    if os.path.lexists(target):
        return f"{target.relative_to(root)} already exists"
    if not os.path.lexists(folder):
        return ""
    if folder.is_symlink() or not folder.is_dir():
        return f"{folder.relative_to(root)} exists and is not a folder"
    if chain.has_manifest(folder):
        return f"{folder.relative_to(root)} has a step list"
    # Other old graphs in the folder leave it for folders of their own in the same plan.
    others = [p.name for p in folder.iterdir()
              if p != path and not p.name.startswith(".") and not p.name.endswith(OLD) and executable(p)]
    if others:
        return (f"{folder.relative_to(root)} also holds the executable {sorted(others)[0]}. "
                "A post-processor folder has one executable, its graph")
    if folder != path.parent and any(folder.iterdir()):
        used = {Path(os.path.abspath(path.parent / ref.path)) for ref in references(text)}
        if not any(file.is_relative_to(folder) for file in used):
            return f"{folder.relative_to(root)} exists and this graph uses nothing in it"
    return ""


def plan(home):
    """Every old graph in the library with where it would go, or why it cannot."""
    root = home.presets
    if not root.is_dir():
        return []
    disk.check_root(home)
    active = disk.active_path(home) if os.path.lexists(home.active_preset) else None
    moves = []
    for path in _found(root):
        target = _target(path)
        try:
            info = path.lstat()
            stamp = source_files.identity(info)
            if info.st_nlink != 1:
                raise ValueError("it has a second hard link")
            text = source_files.read(path, expected=stamp)
            problem = _obstacle(root, path, target, text)
            if not problem and path.parent == root:
                chain.check_unreferenced(home, path.name)
        except (OSError, ValueError) as error:
            stamp, problem = None, str(error) or type(error).__name__
        moves.append(Move(path, target, stamp, joins=target.parent != path.parent and target.parent.is_dir(),
                          active=bool(active and active.exists() and path.samefile(active)), conflict=problem))
    shared = {m.target for m in moves if sum(o.target == m.target for o in moves) > 1}
    result = []
    for move in moves:
        problem = move.conflict
        if not problem and move.target in shared:
            problem = f"another file would also become {move.target.relative_to(root)}"
        if not problem:
            try:
                # A dry run of the link rewriting. A same-name prompt cannot follow a renamed file.
                list(library._updates(root, {move.source: move.target}))
            except (OSError, ValueError) as error:
                problem = str(error) or type(error).__name__
        result.append(Move(move.source, move.target, move.stamp, move.joins, move.active, problem))
    return result


def apply(home, moves):
    """Do exactly the reviewed plan. Returns the number of files whose links were rewritten."""
    moves = list(moves)
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True), ExitStack() as stack:
        if plan(home) != moves:
            raise ValueError("The library changed since this plan was made. Review it again.")
        if blocked := [m for m in moves if m.conflict]:
            raise ValueError(f"Nothing was changed. {blocked[0].describe(home.presets)}.")
        if not moves:
            return 0
        active = disk.active_path(home) if os.path.lexists(home.active_preset) else None
        selected = next((m.target.parent for m in moves if m.active), active)
        folders = list(dict.fromkeys(m.target.parent for m in moves if not m.target.parent.is_dir()))
        return library.relocate(home, stack, {m.source: m.target for m in moves},
                                {m.source: m.stamp for m in moves}, active, selected, folders=folders)
