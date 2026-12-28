"""Makes your folder importable as `mine`, in Python and in the languages that become Python.

`from mine.words.names import fix` is the node `fix` in words/names.py, .coco (Coconut) or .hy (Hy).
Coconut and Hy are turned into Python once for each change, and then cost nothing extra to run.
"""
from __future__ import annotations

import ast
import hashlib
import importlib
from importlib.machinery import ModuleSpec
from importlib.util import spec_from_file_location
import os
from pathlib import Path
import shutil
import subprocess
import sys

from .models import Text

ENDINGS = '.py', '.coco', '.hy'


class CannotLoad(RuntimeError):
    """Why a file cannot be used, in words for the person who wrote it."""


def from_coconut(path: Path, made: Path):
    program = shutil.which('coconut')
    if not program:
        raise CannotLoad(f'{path.name} needs Coconut, which is not installed')
    half = made.with_name(f'new-{made.name}')
    result = subprocess.run([program, '--quiet', '--line-numbers', '--target', '3.12', path, half],
                            capture_output=True, text=True, timeout=60)
    if result.returncode or not half.is_file():
        reason = [line for line in (result.stderr or result.stdout).splitlines() if 'Error' in line]
        raise CannotLoad(f'{path.name}: {reason[-1].strip() if reason else "Coconut could not read it"}')
    half.replace(made)


def from_hy(path: Path, made: Path):
    try:
        from hy.compiler import hy_compile
        from hy.reader import read_many
    except ImportError:
        raise CannotLoad(f'{path.name} needs Hy, which is not installed') from None
    try:
        tree = hy_compile(read_many(path.read_text(encoding='utf-8'), filename=str(path)), '__main__')
    except Exception as problem:
        raise CannotLoad(f'{path.name}: {str(problem).strip().splitlines()[-1]}') from None
    made.write_text(ast.unparse(tree), encoding='utf-8')


def to_python(path: Path, home: Path) -> Path:
    """The file itself, or the Python that it was turned into."""
    make = {'.coco': from_coconut, '.hy': from_hy}.get(path.suffix)
    if not make:
        return path
    folder = home / '.gruve/python'
    folder.mkdir(parents=True, exist_ok=True)
    mark = hashlib.sha256(path.read_bytes()).hexdigest()[:16]
    name = '-'.join(path.relative_to(home).parts) if path.is_relative_to(home) else path.name
    made = folder / f'{name}-{mark}.py'
    if not made.exists():
        for older in folder.glob(f'{name}-*'):
            older.unlink(missing_ok=True)
        make(path, made)
    return made


class Finder:
    """Finds `mine` and what is in it. Nothing in your folder can hide a module of Python's own this way."""

    def __init__(self, home: Path):
        self.home = Path(home)

    def find_spec(self, name, path=None, target=None):
        if name.partition('.')[0] != 'mine':
            return None
        place = self.home.joinpath(*name.split('.')[1:])
        if place.is_dir():
            spec = ModuleSpec(name, None, is_package=True)
            spec.submodule_search_locations = [str(place)]
            return spec
        for ending in ENDINGS:
            source = place.with_name(place.name + ending)
            if source.is_file():
                return spec_from_file_location(name, to_python(source, self.home))
        return None


def open_home(home: Path):
    """Use this folder as `mine` from now on."""
    sys.meta_path[:] = [finder for finder in sys.meta_path if not isinstance(finder, Finder)]
    for name in [name for name in sys.modules if name.partition('.')[0] == 'mine']:
        del sys.modules[name]
    sys.meta_path.insert(0, Finder(home))
    sys.dont_write_bytecode = True
    Text.home = Path(home)
    importlib.invalidate_caches()


def to_module(path: Path, home: Path, library: Path | None = None) -> str:
    """What to import for a file: mine.words.names, or gruve.examples.race."""
    root, name = (library, 'gruve') if library and path.is_relative_to(library) else (home, 'mine')
    return '.'.join([name, *path.relative_to(root).with_suffix('').parts])


def load(path: Path, home: Path):
    """The module of a file, from your folder or from the examples of the library."""
    open_home(home)
    path = Path(os.path.abspath(path))
    if path.is_relative_to(home):
        return importlib.import_module(to_module(path, home))
    spec = spec_from_file_location('gruve_example', to_python(path, home))
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module
