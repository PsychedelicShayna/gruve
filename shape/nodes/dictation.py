"""Puts a post-processor into the menu of the GRUVE that you dictate with, and takes it out again.

GRUVE offers whatever is in `presets`, in its settings folder. What is written there is one small file
in the form that GRUVE has for post-processors, NAME.post.py, and next to it one step that starts yours.
Your own file stays where it is, so what you save counts from the next dictation on.

If yours fails, GRUVE pastes nothing and keeps the words in its history. The same goes if it means
nothing to come out. Nothing else of GRUVE is changed, and no file that was not made here is touched.
"""
from __future__ import annotations

import os
from pathlib import Path
import re
import shutil

from ...core import files, paths
from ..filters.presets import Presets

MARK = 'Made by the post-processor editor.'
LAUNCHER = 'gruve-post-processors'
ENDING = '.post.py'

ENTRY = '''#!/usr/bin/env python3
"""{mark} It runs {target}

Change that file, and not this one. This one is written again, or removed, from the editor.
"""
from gruve.post import graph, node, paste, run, source

said = source()
made = node('{name}/run.py', said)
out = paste(made)
process = graph(out)

if __name__ == '__main__':
    run(process)
'''

STEP = '''"""{mark} It runs {target}"""
import subprocess

from gruve.post import Value

COMMAND = {command!r}


def process(value):
    """What it writes goes into your window. If it writes nothing, nothing is pasted."""
    running = subprocess.Popen(COMMAND, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE)
    try:
        made, problem = running.communicate(value.text, timeout=85)
    except subprocess.TimeoutExpired:
        running.terminate()
        raise RuntimeError('It took longer than 85 seconds') from None
    if running.returncode:
        raise RuntimeError(problem.strip() or f'It ended with {{running.returncode}}')
    return Value(made) if made else None
'''


def find_launcher() -> str:
    """The command that runs post-processors. One that is installed keeps its place through updates."""
    return shutil.which(LAUNCHER) or str(Path(__file__).resolve().parents[2] / 'apps/nodes' / LAUNCHER)


class Dictation:
    """The menu of GRUVE. What an entry runs is always named as file:node, so it never becomes another node."""

    def __init__(self, root: Path | None = None):
        self.root = Path(root or paths.settings_folder())
        self.presets = Presets(self.root)

    @property
    def is_there(self) -> bool:
        """Whether there is a GRUVE on this computer to put it into."""
        return self.presets.presets.is_dir()

    @property
    def used(self) -> str:
        """What GRUVE does with your words now: the name in its menu, or ''."""
        return self.presets.preset() or ''

    def _is_ours(self, path: Path) -> bool:
        try:
            return MARK in path.read_text(encoding='utf-8')
        except (OSError, UnicodeError):
            return False

    def entries(self) -> dict[str, str]:
        """Everything in the menu that was made here, as {name: what it runs}."""
        found = {}
        for entry in sorted(self.presets.presets.glob(f'*{ENDING}')) if self.is_there else ():
            if self._is_ours(entry) and (runs := re.search(r'It runs (.+)$', entry.read_text(encoding='utf-8'), re.M)):
                found[entry.name] = runs[1]
        return found

    def find(self, target: str) -> str:
        """The name in the menu that runs this one, or ''."""
        return next((name for name, runs in self.entries().items() if runs == target), '')

    def find_name(self, wanted: str) -> str:
        """A name that is free, both for the entry and for the folder with its step."""
        name, number, folder = wanted, 1, self.presets.presets
        while os.path.lexists(folder / name) or os.path.lexists(folder / f'{name}{ENDING}'):
            number += 1
            name = f'{wanted}_{number}'
        return name

    def add(self, target: str, home: Path) -> str:
        """Put it into the menu, or write it again if it is there. Returns its name."""
        entry = self.find(target)
        name = entry.removesuffix(ENDING) or self.find_name(target.rpartition(':')[2])
        self._write(name, target, home)
        return f'{name}{ENDING}'

    def follow(self, old: Path, new: Path, home: Path) -> None:
        """A file or a folder has moved. Whatever in the menu runs something in it runs that where it is now."""
        for entry, target in self.entries().items():
            file, _, node = target.rpartition(':')
            if Path(file).is_relative_to(old):
                self._write(entry.removesuffix(ENDING), f'{new / Path(file).relative_to(old)}:{node}', home)

    def _write(self, name: str, target: str, home: Path) -> None:
        folder = self.presets.presets
        step = folder / name / 'run.py'
        if step.exists() and not self._is_ours(step):
            raise ValueError(f'{step} was changed by someone, so it stays as it is')
        words = {
            'mark': MARK,
            'target': target,
            'name': name,
            'command': [find_launcher(), 'run', target, '--home', str(home)],
        }
        step.parent.mkdir(exist_ok=True)
        files.save(step, STEP.format(**words))
        files.save(folder / f'{name}{ENDING}', ENTRY.format(**words))
        (folder / f'{name}{ENDING}').chmod(0o755)

    def use(self, name: str) -> None:
        """Choose this name in the menu. '' stands for your words as they are.

        So does one that is gone, or that has to be approved in GRUVE itself each time, because it sends
        your words somewhere while you speak.
        """
        if name and (self.presets.presets / name).exists():
            self.presets.activate_preset(name, lambda _: False)
        if self.used != name:
            self.presets.activate_preset(None, lambda _: False)

    def remove(self, target: str, instead: str = '') -> None:
        """Take it out of the menu. If it was in use, GRUVE goes on with `instead`."""
        entry = self.find(target)
        if not entry:
            return
        if self.used == entry:
            self.use(instead)
        name = entry.removesuffix(ENDING)
        (self.presets.presets / entry).unlink()
        step = self.presets.presets / name / 'run.py'
        if self._is_ours(step):
            step.unlink()
            if not any(step.parent.iterdir()):
                step.parent.rmdir()
