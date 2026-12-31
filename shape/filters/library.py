"""Create, rename and delete filters without losing a concurrent change."""
import ctypes
import os
import shutil
from pathlib import Path

from . import chain
from .stages import ENTRY, post_entry
from ...core import files
from ...core.files import executable


def rename(source: Path, target: Path, *, exchange: bool = False) -> None:
    """Publish without clobbering a concurrent creation, or swap two existing trees."""
    # Linux renameat2: AT_FDCWD, RENAME_NOREPLACE / RENAME_EXCHANGE.
    renameat2 = ctypes.CDLL(None, use_errno=True).renameat2
    if renameat2(-100, os.fsencode(source), -100, os.fsencode(target), 2 if exchange else 1):
        code = ctypes.get_errno()
        raise OSError(code, os.strerror(code), str(target))


def check_root(home):
    if home.presets.is_symlink():
        raise ValueError('Refusing to manage a symlinked presets directory')


def _path(home, name):
    check_root(home)
    if (not name or not name.isprintable() or name.strip() != name or name.startswith('.')
            or '/' in name or '\\' in name or name == 'none'):
        raise ValueError('Use a visible filter name without path separators; “none” is reserved')
    return home.presets / name


def new_path(home, name) -> Path:
    path = _path(home, name)
    if os.path.lexists(path):
        raise FileExistsError(f'Filter {name!r} already exists')
    if os.path.lexists(path.with_name(f'.{name}.chain.json')):
        raise FileExistsError(f'Filter {name!r} already has a chain definition')
    if name == ENTRY:
        raise ValueError(f'{ENTRY} is the graph inside a post-processor. Choose another name')
    return path


def preset_path(home, name, *, allow_links=False) -> Path:
    path = _path(home, name)
    if path.is_symlink() or not (path.is_dir() or executable(path)):
        raise ValueError(f'Expected a filter directory or executable, not a link: {name!r}')
    if not allow_links and path.is_dir() and any(p.is_symlink() for p in path.iterdir()):
        raise ValueError(f'Filter {name!r} contains symlinks')
    return path


def processor_path(home, name, *, allow_links=False) -> Path:
    """Resolve a selectable item. Only a folder with its own graph can be nested.

    Script folders and editable manifests keep their single-component names.
    Never turn a relative path into permission to run an arbitrary helper.
    """
    if not isinstance(name, str):
        raise ValueError("Choose a post-processor.")
    if "/" not in name:
        return preset_path(home, name, allow_links=allow_links)
    if any(not part or part != part.strip() or not part.isprintable() or part.startswith(".")
           or part == "__pycache__" or "\\" in part for part in name.split("/")):
        raise ValueError("Choose a visible folder inside the post-processor library.")
    from ...post.files import checked, identity
    check_root(home)
    path = checked(home.presets, home.presets / name)
    entry = post_entry(path)
    if entry is None:
        raise ValueError(f"{name} has no {ENTRY}. Choose a folder that holds a graph.")
    identity(entry)
    return path


def active_path(home):
    link = home.active_preset
    if link.is_symlink():
        # Keep the selected stage's name even when that stage is itself a
        # symlink. Moving the pipeline moves the link, not its final target.
        direct = Path(os.path.abspath(link.parent.resolve() / link.readlink()))
        presets = home.presets.resolve()
        if direct.is_relative_to(presets) and direct.parent != presets:
            return direct
        return link.resolve()
    if os.path.lexists(link):
        raise ValueError('active-preset is not a symlink; refusing to replace or delete it')
    return None


def rename_filter(home, source, name):
    with chain.lock(home):
        chain.check_unreferenced(home, source.name)
        with chain.scripts_in_use(home, replacing=True):
            _move(home, source, name)


def _move(home, source, name):
    target = new_path(home, name)
    if source.is_file() and source.name.endswith('.action') != name.endswith('.action'):
        raise ValueError('Renaming must preserve whether the filter is an .action')
    active = active_path(home)
    old = source.resolve()
    sidecar = chain.manifest(source) if source.is_file() else None
    rename(source, target)
    moved = False
    try:
        if sidecar and os.path.lexists(sidecar):
            rename(sidecar, chain.manifest(target))
            moved = True
        if active is not None and active.is_relative_to(old):
            files.point(home.active_preset, target / active.relative_to(old))
    except OSError:
        if moved:
            rename(chain.manifest(target), sidecar)
        rename(target, source)
        raise


def remove_filter(home, path, original, active, selected):
    # Never delete a newly substituted symlink or silently change another selection.
    path = preset_path(home, path.name)
    if not os.path.samestat(original, path.lstat()):
        raise ValueError('Filter changed; choose Delete again')
    if active_path(home) != active:
        raise ValueError('Active filter changed; choose Delete again')
    if selected:
        home.select_preset(None)
    try:
        if path.is_dir():
            shutil.rmtree(path)
        else:
            sidecar = chain.manifest(path)
            path.unlink()
            sidecar.unlink(missing_ok=True)
    except OSError:
        if selected and active.exists() and not os.path.lexists(home.active_preset):
            files.point(home.active_preset, active)
        raise
