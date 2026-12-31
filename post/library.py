"""The Studio tree is the actual folder. Changes use the recorder's write locks."""
from __future__ import annotations

from contextlib import ExitStack
from dataclasses import dataclass
import os
from pathlib import Path
import stat
import tempfile

from ..core import files
from ..shape.filters import chain, library, source_files, stages
from .files import ENTRY, checked, identity, is_graph, references, validate_edits


@dataclass(frozen=True)
class Entry:
    path: Path
    kind: str
    stamp: tuple

    @property
    def folder(self):
        return self.kind == "Folder"


def entries(root):
    """List ordinary files without following links or importing user code."""
    def walk(folder):
        for file in sorted(folder.iterdir(), key=lambda p: p.name.casefold()):
            if file.name.startswith(".") or file.name == "__pycache__":
                continue
            try:
                info = file.lstat()
            except FileNotFoundError:
                continue
            if stat.S_ISDIR(info.st_mode):
                kind = "Folder"
            elif stat.S_ISREG(info.st_mode) and info.st_nlink == 1:
                kind = ("Post-processor" if is_graph(file) else
                        "Python" if file.suffix == ".py" else
                        "Markdown" if file.suffix == ".md" else
                        "Action" if file.suffix == ".action" else "File")
            else:
                kind = "Link" if stat.S_ISLNK(info.st_mode) else "Protected"
            yield Entry(file, kind, source_files.identity(info))
            if kind == "Folder":
                yield from walk(file)
    return tuple(walk(root))


def destination(root, parent, name):
    if (not name or not name.isprintable() or name != name.strip() or name in ("none", "__pycache__")
            or name.startswith(".") or "/" in name or "\\" in name or len(name.encode()) > 250):
        raise ValueError("Choose a visible name without slashes.")
    path = checked(root, parent / name, exists=False)
    if not path.parent.is_dir():
        raise ValueError("Choose an existing folder.")
    if name == ENTRY and path.parent == Path(root).absolute():
        raise ValueError(f"Put {ENTRY} in a folder. The folder is the post-processor.")
    if os.path.lexists(path) or (path.parent == root and chain.has_manifest(path)):
        raise FileExistsError(f"{name} already exists. Choose another name.")
    return path


def mkdir(home, parent, name):
    with chain.lock(home, timeout=.5):
        path = destination(home.presets, parent, name)
        path.mkdir(mode=0o700)
        return path


def _stage(stack, file, text, mode, *, directory=None):
    raw = text.encode()
    if len(raw) > source_files.MAX_SOURCE or b"\x00" in raw:
        raise ValueError("Use a UTF-8 text file up to 256 KiB.")
    if file.suffix == ".py":
        try:
            compile(text, str(file), "exec", dont_inherit=True)
        except SyntaxError as error:
            raise ValueError(f"{file.name}, line {error.lineno} · {error.msg}") from None
    with tempfile.NamedTemporaryFile(dir=directory or file.parent, prefix=".studio-", delete=False) as f:
        path = Path(f.name)
        stack.callback(path.unlink, missing_ok=True)
        os.fchmod(f.fileno(), mode & 0o777)
        f.write(raw)
        f.flush()
        os.fsync(f.fileno())
    return path


def save(home, file, text, expected):
    return save_many(home, {file: (text, expected)})[file]


def save_many(home, changes, *, entry=None, live=None):
    """Publish linked edits together. Keep the old files until the whole change passes.

    `live` is a Luna step to run before the one new graph among them.
    """
    root = home.presets
    with chain.lock(home, timeout=.5), ExitStack() as stack:
        if any(expected is not None for _, expected in changes.values()):
            stack.enter_context(chain.scripts_in_use(home, replacing=True))
        staged = {}
        created = []

        def discard():
            for folder in created:
                chain.manifest(folder).unlink(missing_ok=True)
                folder.rmdir()
        stack.callback(discard)  # Runs after the staged files are gone, and only if the save failed.
        for file, (text, expected) in changes.items():
            file = checked(root, file, exists=expected is not None)
            if expected is None:
                if is_graph(file) and not os.path.lexists(file.parent):
                    # A new post-processor is its folder. Create both in the same save.
                    destination(root, file.parent.parent, file.parent.name).mkdir(mode=0o700)
                    created.append(file.parent)
                destination(root, file.parent, file.name)
                mode = 0o700 if is_graph(file) else 0o600
            else:
                mode = expected[2]
                if identity(file) != expected:
                    raise ValueError(f"{file.name} changed on disk. Right-click it and choose Duplicate "
                                     "to keep your draft, or reload.")
            staged[file] = (_stage(stack, file, text, mode), expected)
        if entry is not None:
            validate_edits(root, entry, {path: text for path, (text, _) in changes.items()})
        published = []
        try:
            for file, (pending, expected) in staged.items():
                if expected is not None and identity(file) != expected:
                    raise ValueError(f"{file.name} changed while saving. Reload it first.")
                library.rename(pending, file, exchange=expected is not None)
                published.append((file, pending, expected is not None))
            if live:
                folder, = created  # Never set on a post-processor that exists already.
                chain.write(chain.manifest(folder), folder, [live, {"type": "file", "name": ENTRY}])
            for file, (_, expected) in staged.items():
                if expected is None and is_graph(file):
                    # A folder of scripts cannot also become a graph by gaining this file.
                    chain.before_graph(file.parent, stages.post_entry(file.parent))
            stamps = {file: identity(file) for file in staged}
            created.clear()
            return stamps
        except BaseException:
            for file, pending, replaced in reversed(published):
                library.rename(file, pending, exchange=replaced)
            raise


def live_editing(path):
    """The Luna step saved in front of a graph, for a copy of it."""
    return chain.luna_step(chain._read(path)) if chain.has_manifest(path) else None


def publish(home, folder, entry, contents, *, originals=None, live=None):
    """Publish one new folder in a single rename, or leave no part of it visible.

    `live` is a Luna step to run before the new graph.
    """
    root = home.presets
    with chain.lock(home, timeout=.5), ExitStack() as stack:
        folder = destination(root, folder.parent, folder.name)
        if entry not in contents or entry != folder / ENTRY:
            raise ValueError(f"A new post-processor starts at {ENTRY} in its own folder.")
        temp = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix=".studio-", dir=folder.parent)))
        stage = temp / "files"
        stage.mkdir(mode=0o700)
        for path, text in contents.items():
            # The layout of a drawn graph is hidden. Every other file has a visible name.
            checked(root, path.with_name(ENTRY) if path == folder / stages.LAYOUT else path, exists=False)
            target = stage / path.relative_to(folder)
            target.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            raw = _stage(stack, target, text, 0o700 if path == entry else 0o600)
            library.rename(raw, target)
        if live:
            chain.write(chain.manifest(stage), stage, [live, {"type": "file", "name": entry.name}])
        validate_edits(root, entry, contents)
        for file, expected in (originals or {}).items():
            if identity(file) != expected:
                raise ValueError(f"{file.name} changed while copying. Reload it first.")
        library.rename(stage, folder)


def _keep_graph(path):
    """Live editing belongs to the folder. Without its graph the folder would not run."""
    if is_graph(path) and chain.has_manifest(path.parent):
        raise ValueError("Turn live editing off before removing the graph from this folder.")


def translated(path, moves):
    for old, new in moves.items():
        if path.is_relative_to(old):
            return new / path.relative_to(old)
    return path


def _links(root):
    for entry in entries(root):
        if entry.kind not in ("Post-processor", "Python"):
            continue
        text = source_files.read(entry.path, expected=entry.stamp)
        for ref in references(text):
            target = Path(os.path.abspath(entry.path.parent / ref.path))
            if target.is_relative_to(root):
                yield entry, text, ref, target
        if source_files.paired_prompt(text):
            yield entry, text, None, entry.path.with_suffix(".md")


def uses(root, path):
    return tuple(entry.path for entry, _, _, target in _links(root) if target == path)


def trash(home, entry, move_to_trash):
    """Hand one unreferenced file or empty folder to the desktop. Never unlink on failure."""
    root = home.presets
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True):
        path = checked(root, entry.path)
        if source_files.identity(path.lstat()) != entry.stamp:
            raise ValueError("This file changed. Refresh Files and try again.")
        if entry.folder:
            if any(item.name != stages.LAYOUT for item in path.iterdir()):
                raise ValueError("Only empty folders can go to Trash. Move their contents first.")
        else:
            identity(path)
        active = library.active_path(home)
        if active is not None and (active.is_relative_to(path) or path.is_relative_to(active)):
            raise ValueError("Select a different post-processor before removing this file.")
        if path.parent == root:
            chain.check_unreferenced(home, path.name)
        if path.parent != root:
            _keep_graph(path)
        if chain.has_manifest(path) or (path.parent != root and chain.has_manifest(path.parent)
                                        and not chain.live_graph(path.parent)):
            raise ValueError("This item is part of a step list. Remove it from the list first.")
        if links := uses(root, path):
            raise ValueError(f"{links[0].relative_to(root)} uses this file. Remove that link first.")
        if source_files.identity(path.lstat()) != entry.stamp:
            raise ValueError("This file changed. Refresh Files and try again.")
        move_to_trash(path)


def _updates(root, moves):
    """Apply replacements at AST spans only, leaving comments and unrelated strings alone."""
    changes, sources = {}, {}
    for entry, text, ref, target in _links(root):
        script = translated(entry.path, moves)
        asset = translated(target, moves)
        if ref is None:
            if script.with_suffix(".md") != asset:
                raise ValueError(f"Move the folder containing {entry.path.name} and its same-name prompt together.")
            continue
        if Path(os.path.abspath(script.parent / ref.path)) == asset:
            continue
        relative = os.path.relpath(asset, script.parent)
        substitute = repr(relative)
        sources[entry] = text
        changes.setdefault(entry, []).append((ref.start, ref.end, substitute.encode()))
    for entry, edits in changes.items():
        data = sources[entry].encode()
        for start, end, replacement in sorted(edits, reverse=True):
            data = data[:start] + replacement + data[end:]
        yield entry, data.decode()


def move(home, old, new, expected):
    """Relocate one entry and retarget readable graph and prompt links as one locked change."""
    return move_many(home, [(old, new, expected)])


def move_many(home, changes):
    """Check all destinations first. Rewrite a link once, with both ends in their final places."""
    root = home.presets
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True), ExitStack() as stack:
        moves, stamps = {}, {}
        for old, new, expected in changes:
            old = checked(root, old)
            new = destination(root, new.parent, new.name)
            if source_files.identity(old.lstat()) != expected:
                raise ValueError("The selected item changed on disk. Refresh Files.")
            if old in moves or new in moves.values():
                raise ValueError(f"Two selected items would share {new.name}. Rename one first.")
            if any(old.is_relative_to(p) or p.is_relative_to(old) for p in moves):
                raise ValueError("Select the folder alone to move everything in it.")
            folder = old.is_dir()
            if old.name in (ENTRY, stages.DRAWING) and (old.parent / stages.DRAWING).is_file():
                raise ValueError(f"{ENTRY} and {stages.DRAWING} belong together. Move their folder instead.")
            if not folder:
                identity(old)
                if is_graph(old) != is_graph(new):
                    raise ValueError(f"A graph is always named {ENTRY}. Rename its folder instead.")
                if old.suffix != new.suffix:
                    raise ValueError("Keep the original file extension.")
            if old.parent == root:
                chain.check_unreferenced(home, old.name)
            elif not folder:
                _keep_graph(old)
            if (chain.has_manifest(old) and (not folder or new.parent != root)
                    and not (folder and chain.live_graph(old))):
                raise ValueError("This entry uses a step list. Keep the original in place and use a graph copy.")
            if not folder and old.stat().st_mode & 0o111 and not is_graph(old):
                for parent in (old.parent, new.parent):
                    if parent != root and chain.has_manifest(parent):
                        raise ValueError("Remove the script from the folder’s step list first.")
            moves[old], stamps[old] = new, expected
        if any(new.is_relative_to(old) for new in moves.values() for old in moves):
            raise ValueError("Choose a destination outside the selected folders.")
        active = library.active_path(home)
        # A post-processor is selected as a folder but is really its graph. If
        # the graph itself moves to another folder, keep the microphone on it.
        real = active
        if active and (active / ENTRY).is_file():
            real = active / ENTRY
        selected = translated(real, moves) if real is not None else None
        if selected == real:
            selected = active
        elif is_graph(selected):
            selected = selected.parent
        elif selected.parent != root:
            raise ValueError("Select another post-processor before moving the active scripts into a folder.")
        return relocate(home, stack, moves, stamps, active, selected)


def relocate(home, stack, moves, stamps, active, selected, *, folders=(), lists=()):
    """Carry out checked moves under the caller's locks, or leave everything as it was.

    Links are rewritten first, then `folders` are created, then the renames happen.
    `lists` are further renames, which put prepared step lists in place.
    """
    root = home.presets
    staged = []
    for entry, text in _updates(root, moves):
        temp = _stage(stack, entry.path, text, entry.stamp[2], directory=root)
        staged.append((entry, temp))
    replaced, made, moved = [], [], []
    try:
        for path, stamp in stamps.items():
            if source_files.identity(path.lstat()) != stamp:
                raise ValueError(f"{path.name} changed. Refresh Files and try again.")
        for entry, temp in staged:
            if identity(entry.path) != entry.stamp:
                raise ValueError(f"{entry.path.name} changed. Refresh Files and try again.")
            library.rename(temp, entry.path, exchange=True)
            replaced.append((entry.path, temp))
        for folder in folders:
            folder.mkdir(mode=0o700)
            made.append(folder)
        for old, new in (*moves.items(), *lists):
            library.rename(old, new)
            moved.append((new, old))
        for parent in {p.parent for p in (*moves.keys(), *moves.values()) if p.parent != root}:
            if os.access(parent / ENTRY, os.X_OK):
                chain.before_graph(parent, stages.post_entry(parent))
        if selected != active:
            files.point(home.active_preset, selected)
    except BaseException:
        for new, old in reversed(moved):
            library.rename(new, old)
        for folder in reversed(made):
            folder.rmdir()
        for file, temp in reversed(replaced):
            library.rename(temp, file, exchange=True)
        raise
    return len(replaced)
