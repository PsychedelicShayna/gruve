"""Menus for the filters: create, edit, rename, delete and activate."""
import subprocess
import tempfile
from pathlib import Path

from .. import menu
from ...shape.filters import chain
from ...shape.filters.library import active_path, check_root, new_path, preset_path, remove_filter, rename, rename_filter

_STARTER = '''#!/usr/bin/env python3
"""Read the transcript on stdin and write the filtered text on stdout."""
import sys

text = sys.stdin.read()
sys.stdout.write(text)
'''


def _delete(home, path):
    original = path.lstat()
    active = active_path(home)
    selected = active is not None and active.is_relative_to(path.resolve())
    message = 'This permanently deletes the filter and all its files.'
    if selected:
        message += ' The active selection will switch to raw transcript.'
    if menu.choose('Delete filter?', ['Cancel', f'Delete {path.name}'], message=message) != 1:
        return
    with chain.lock(home):
        chain.check_unreferenced(home, path.name)
        remove_filter(home, path, original, active, selected)


def _launch(directory, *command):
    subprocess.Popen(['alacritty', '--working-directory', str(directory.resolve()), '-e', *command],
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                     start_new_session=True)


def _neovim(path):
    if path.is_dir():
        files = sorted(p for p in path.iterdir() if not p.is_symlink() and p.is_file())
        if not files:
            raise ValueError('No regular files to edit; open the directory in NeoPi instead')
        if len(files) > 1:
            index = menu.choose('Open in Neovim', [p.name for p in files])
            if index is None:
                return
            path = files[index]
        else:
            path = files[0]
    if path.parent.is_symlink() or path.is_symlink() or not path.is_file():
        raise ValueError('Refusing to edit a link or missing file')
    _launch(path.parent, 'nvim', '--', str(path.resolve()))


def _create(home):
    kind = menu.choose('Create new filter', ['Generate with a prompt', 'Start manually in Neovim',
                                              'Build a chain in web UI'])
    if kind is None:
        return
    name = menu.prompt('Filter name')
    if name is None:
        return
    target = new_path(home, name)
    if kind == 0:
        from . import generate
        generate.create(home, name)
    elif kind == 2:
        from . import studio
        target.mkdir(mode=0o700)
        studio.open_editor(home, name)
    else:
        with tempfile.TemporaryDirectory(dir=home.presets, prefix='.new-') as temp:
            stage = Path(temp) / '10-filter.py'
            stage.write_text(_STARTER)
            stage.chmod(0o700)
            rename(Path(temp), target)
        _neovim(target / stage.name)


def _actions(home, name):
    actions = ['Make active', 'Edit with a prompt', 'Open in Neovim',
               'Open directory in NeoPi', 'Open in web UI', 'Rename', 'Delete']
    index = menu.choose(name, actions)
    if index is None:
        return
    path = preset_path(home, name, allow_links=True)
    action = actions[index]
    if action == 'Make active':
        active_path(home)
        preset_path(home, name)
        home.select_preset(name)
    elif action == 'Edit with a prompt':
        from . import generate
        generate.edit(home, name)
    elif action == 'Open in Neovim':
        _neovim(path)
    elif action == 'Open directory in NeoPi':
        _launch(path if path.is_dir() else path.parent, 'npi-nightly')
    elif action == 'Open in web UI':
        from . import studio
        studio.open_editor(home, name)
    elif action == 'Rename':
        new = menu.prompt('Rename filter', name)
        if new is not None and new != name:
            rename_filter(home, preset_path(home, name, allow_links=True), new)
    else:
        _delete(home, path)


def _manage(home):
    check_root(home)
    home.ensure_presets()
    names = home.preset_names()
    active = active_path(home)
    rows = ['Create new filter', ('●' if active is None else '○') + ' Raw transcript (no filter)']
    selected = 1 if active is None else 0
    for name in names:
        path = home.presets / name
        current = active is not None and not path.is_symlink() and active.is_relative_to(path.resolve())
        if current:
            selected = len(rows)
        label = 'symlink' if path.is_symlink() else 'pipeline' if path.is_dir() else 'file'
        rows.append(f"{'●' if current else '○'} {name}  ·  {label}")
    message = f'Active: {active}' if active is not None and selected == 0 else None
    index = menu.choose('Post-processing filters', rows, selected, message)
    if index == 0:
        _create(home)
    elif index == 1:
        active_path(home)
        home.select_preset(None)
    elif index is not None:
        _actions(home, names[index - 2])


def manage(home):
    try:
        _manage(home)
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as exc:
        menu.error(f'gruve: {exc}')
