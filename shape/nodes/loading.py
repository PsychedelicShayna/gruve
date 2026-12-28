"""Makes your folder importable as `mine`: `from mine.words.names import fix` is `fix` in words/names.py."""
from __future__ import annotations

import importlib
from importlib.machinery import ModuleSpec, SourceFileLoader
from importlib.util import module_from_spec, spec_from_file_location
import os
from pathlib import Path
import sys

from . import running
from .models import Text

class CannotLoad(RuntimeError):
    """Why a file cannot be used, in words for the person who wrote it."""


class Loader(SourceFileLoader):
    """Reads a file, or what is being written in it now."""

    def get_data(self, path):
        return running.texts[path].encode('utf-8') if path in running.texts else super().get_data(path)


def find_source(name: str, path: Path):
    return spec_from_file_location(name, str(path), loader=Loader(name, str(path)))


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
        source = place.with_name(f'{place.name}.py')
        return find_source(name, source) if source.is_file() else None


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
    spec = find_source('gruve_example', path)
    module = module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module
