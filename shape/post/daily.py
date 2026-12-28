"""Putting a post-processor to use: as a command, and in GRUVE dictation as it is installed.

Nothing of GRUVE is changed for this. Dictation runs the Python post-processors it finds in its own
folder, in a worker of its own. `write_bridge` puts two small files there: a graph in GRUVE's own
form, `source → node → paste`, and the one function that node calls. The function loads this library
from where it lies and runs the saved file. So what was made in the editor is what dictation runs,
GRUVE keeps the order of the pastes, and a model is asked by GRUVE itself, with its keys.
"""
import io
from pathlib import Path

from .envelope import Just
from .folders import Home
from .running import run
from .world import Live

MARK = 'Written by the GRUVE post-processor editor.'
GRAPH = '''#!/usr/bin/env python3
"""{name}. {mark}

What runs is {file}
Change it there, in the editor. This file only hands the text over and asks GRUVE to paste the answer.
"""
from gruve.post import graph, node, paste, run, source

said = source()
made = node({node!r}, said)
deliver = paste(made)
process = graph(deliver)

if __name__ == "__main__":
    run(process)
'''
NODE = '''"""{name}. {mark}

Runs the saved file below with the library of the editor. Both are read each time, so what is
saved in the editor is what the next dictation uses. Delete this file and {graph} to stop.
"""
import importlib
import os
import sys
import types

FILE = {file!r}
HOME = {home!r}
LIBRARY = {library!r}


def process(value):
    if not os.path.isfile(FILE):   # Renamed or deleted in the editor. "Use" there writes this file again.
        raise FileNotFoundError(FILE)
    if "gruve_post_editor" not in sys.modules:
        package = types.ModuleType("gruve_post_editor")
        package.__path__ = [LIBRARY]
        sys.modules["gruve_post_editor"] = package
    pasted = importlib.import_module("gruve_post_editor.daily").deliver(FILE, HOME, value.text or "")
    return None if pasted is None else value.with_text(pasted)
'''


class Unusable(RuntimeError):
    """The file cannot be run as it is, or it ran and a node failed before anything was pasted."""


def take(file, home=None, text='', world=None, report=None, stopped=None):
    """Run the post-processor in `file` on `text`: (the take, the world it ran in)."""
    file = Path(file).resolve()
    loaded = Home(home or file.parent).load(file)
    if loaded.graph is None or loaded.problems:
        raise Unusable('\n'.join(map(str, loaded.problems)) or f'{file.name} is not a post-processor')
    world = world if world is not None else Live()
    return run(loaded.graph, Just(text), world, report=report, stopped=stopped, limit=85), world


def failures(done):
    """What went wrong in a take, one line for each node that failed."""
    return [f'{name}: {step.outputs[-1].why if step.outputs else step.state}'
            for name, step in done.steps.items() if step.state == 'failed']


def deliver(file, home=None, text=''):
    """What the post-processor pastes for `text`, or None if it pastes nothing.

    A node that fails is not an error if something was pasted all the same: that is what a
    fallback is for. If nothing was pasted and a node failed, the failure is raised.
    """
    done, world = take(file, home, text, Live(io.StringIO()))
    if world.pasted is None and failures(done):
        raise Unusable('; '.join(failures(done)))
    return world.pasted


def bridge_paths(file, folder):
    name = Path(file).stem
    return Path(folder) / f'{name}.post.py', Path(folder) / f'{name}.editor.py'


def bridge_for(file, folder):
    """The two files in `folder` that let dictation run `file`, if this editor wrote them; else None."""
    graph, node = bridge_paths(file, folder)
    try:
        ours = (MARK in graph.read_text(encoding='utf-8', errors='replace')
                and f'FILE = {str(Path(file).resolve())!r}' in node.read_text(encoding='utf-8', errors='replace'))
    except OSError:
        return None
    return (graph, node) if ours else None


def write_bridge(file, folder, home=None):
    """Write the two files that let GRUVE dictation run `file`. Gives their paths.

    A file that is already there is only replaced if this editor wrote it.
    """
    file, folder = Path(file).resolve(), Path(folder).expanduser()
    if not folder.is_dir():
        raise Unusable(f'{folder} is not a folder')
    graph, node = bridge_paths(file, folder)
    for path in (graph, node):
        if path.exists() and MARK not in path.read_text(encoding='utf-8', errors='replace'):
            raise Unusable(f'{path.name} is already in {folder} and was not written here. Rename one of the two.')
    parts = dict(name=file.stem, mark=MARK, file=str(file), home=str(Path(home or file.parent).resolve()),
                 library=str(Path(__file__).resolve().parent), node=node.name, graph=graph.name)
    node.write_text(NODE.format(**parts), encoding='utf-8')
    node.chmod(0o600)
    graph.write_text(GRAPH.format(**parts), encoding='utf-8')
    graph.chmod(0o700)   # GRUVE offers a post-processor that can be run.
    return graph, node
