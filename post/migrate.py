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
"""
from __future__ import annotations

from contextlib import ExitStack, suppress
from dataclasses import dataclass, replace
import hashlib
import os
from pathlib import Path
import tempfile

from ..core import files as disk_files
from ..core.files import executable
from ..shape.filters import chain, library as disk, source_files
from . import library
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
