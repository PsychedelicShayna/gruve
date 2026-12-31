"""The Studio tree is the actual folder. Changes use the recorder's write locks."""
from __future__ import annotations

from contextlib import ExitStack
from dataclasses import dataclass
import os
from pathlib import Path
import stat
import tempfile

from ..core import files
from ..shape.filters import chain, library, source_files
from .files import checked, identity, references, validate_edits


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
                kind = ("Post-processor" if file.name.endswith(".post.py") else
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


def save_many(home, changes, *, entry=None):
    """Publish linked edits together. Keep the old files until the whole change passes."""
    root = home.presets
    with chain.lock(home, timeout=.5), ExitStack() as stack:
        if any(expected is not None for _, expected in changes.values()):
            stack.enter_context(chain.scripts_in_use(home, replacing=True))
        staged = {}
        for file, (text, expected) in changes.items():
            file = checked(root, file, exists=expected is not None)
            if expected is None:
                destination(root, file.parent, file.name)
                mode = 0o700 if file.name.endswith(".post.py") and file.parent == root else 0o600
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
            return {file: identity(file) for file in staged}
        except BaseException:
            for file, pending, replaced in reversed(published):
                library.rename(file, pending, exchange=replaced)
            raise


def _translated(path, old, new):
    return new / path.relative_to(old) if path.is_relative_to(old) else path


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
            if any(path.iterdir()):
                raise ValueError("Only empty folders can go to Trash. Move their contents first.")
        else:
            identity(path)
        active = library.active_path(home)
        if active is not None and (active.is_relative_to(path) or path.is_relative_to(active)):
            raise ValueError("Select a different post-processor before removing this file.")
        if path.parent == root:
            chain.check_unreferenced(home, path.name)
        if chain.has_manifest(path) or (path.parent != root and chain.has_manifest(path.parent)):
            raise ValueError("This item is part of a step list. Remove it from the list first.")
        if links := uses(root, path):
            raise ValueError(f"{links[0].relative_to(root)} uses this file. Remove that link first.")
        if source_files.identity(path.lstat()) != entry.stamp:
            raise ValueError("This file changed. Refresh Files and try again.")
        move_to_trash(path)


def _updates(root, old, new):
    """Apply replacements at AST spans only, leaving comments and unrelated strings alone."""
    changes, sources = {}, {}
    for entry, text, ref, target in _links(root):
        script = _translated(entry.path, old, new)
        asset = _translated(target, old, new)
        if ref is None:
            if script.with_suffix(".md") != asset:
                raise ValueError(f"Move the folder containing {entry.path.name} and its same-name prompt together.")
            continue
        if Path(os.path.abspath(script.parent / ref.path)) == asset:
            continue
        relative = os.path.relpath(asset, script.parent)
        substitute = f"{ref.callee}(__file__, {relative!r})" if ref.kind == "local" else repr(relative)
        sources[entry] = text
        changes.setdefault(entry, []).append((ref.start, ref.end, substitute.encode()))
    for entry, edits in changes.items():
        data = sources[entry].encode()
        for start, end, replacement in sorted(edits, reverse=True):
            data = data[:start] + replacement + data[end:]
        yield entry, data.decode()


def move(home, old, new, expected):
    """Relocate one entry and retarget readable graph and prompt links as one locked change."""
    root = home.presets
    with chain.lock(home, timeout=.5), chain.scripts_in_use(home, replacing=True), ExitStack() as stack:
        old = checked(root, old)
        new = destination(root, new.parent, new.name)
        if source_files.identity(old.lstat()) != expected:
            raise ValueError("The selected item changed on disk. Refresh Files.")
        if new.is_relative_to(old):
            raise ValueError("Choose a folder outside this one.")
        folder = old.is_dir()
        if not folder:
            identity(old)
            if old.suffix != new.suffix or old.name.endswith(".post.py") != new.name.endswith(".post.py"):
                raise ValueError("Keep the original file extension.")
        if old.parent == root:
            chain.check_unreferenced(home, old.name)
            if chain.has_manifest(old) and (not folder or new.parent != root):
                raise ValueError("This entry uses a step list. Keep the original in place and use a graph copy.")
        if not folder and old.stat().st_mode & 0o111:
            for parent in (old.parent, new.parent):
                if parent != root and chain.has_manifest(parent):
                    raise ValueError("Remove the script from the folder’s step list first.")
            if old.name.endswith(".post.py") and new.parent != root:
                raise ValueError("Keep a selectable post-processor at the top level. Use a copy to nest it.")
        active = library.active_path(home)
        selected = active is not None and active.is_relative_to(old)
        if selected and new.parent != root:
            raise ValueError("Choose a different post-processor before moving the current one into a folder.")
        staged = []
        for entry, text in _updates(root, old, new):
            temp = _stage(stack, entry.path, text, entry.stamp[2], directory=root)
            staged.append((entry, temp))
        replaced = []
        moved = False
        try:
            for entry, temp in staged:
                if identity(entry.path) != entry.stamp:
                    raise ValueError(f"{entry.path.name} changed. Refresh Files and try again.")
                library.rename(temp, entry.path, exchange=True)
                replaced.append((entry.path, temp))
            library.rename(old, new)
            moved = True
            if selected:
                files.point(home.active_preset, _translated(active, old, new))
        except BaseException:
            if moved:
                library.rename(new, old)
            for file, temp in reversed(replaced):
                library.rename(temp, file, exchange=True)
            raise
        return len(replaced)
