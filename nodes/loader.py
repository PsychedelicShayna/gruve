"""Import the Python files of a folder, with text that is not saved yet in place of what is on the disk.

The folder comes last. A file named like one of Python's own modules therefore never replaces that for
the programs we use. Nothing is written into the folder either, such as __pycache__.
"""
import importlib
from importlib.machinery import ModuleSpec
import importlib.util
import sys

from . import now


class FileLoader:
    def __init__(self, path):
        self.path = path

    def create_module(self, spec):
        return None

    def exec_module(self, module):
        text = now.folder.read(self.path)
        now.folder.loaded[str(self.path)] = text
        exec(compile(text, str(self.path), "exec", dont_inherit=True), vars(module))


def describe_module(name, path, *, folders=None):
    spec = ModuleSpec(name, FileLoader(path), origin=str(path), is_package=folders is not None)
    spec.has_location = True  # So that the code can ask for its __file__.
    return spec


class FolderFinder:
    """Finds `shared.text` as shared/text.py, and `shared` as the folder itself."""

    @staticmethod
    def find_spec(name, path=None, target=None):
        folder = now.folder
        place = folder.home.joinpath(*name.split("."))
        inside, file = place / "__init__.py", place.with_name(place.name + ".py")
        if inside in folder.drafts or inside.is_file():
            return describe_module(name, inside, folders=[])
        if file in folder.drafts or file.is_file():
            return describe_module(name, file)
        if place.is_dir() or any(place in draft.parents for draft in folder.drafts):
            # Without places to search, Python asks us for what is inside, also for drafts.
            spec = ModuleSpec(name, None, is_package=True)
            spec.submodule_search_locations = []
            return spec
        return None


def use_folder(folder):
    """From now on, find imports, prompts and notes there."""
    now.folder = folder
    if FolderFinder not in sys.meta_path:
        sys.meta_path.append(FolderFinder)


def is_known_elsewhere(name):
    """Whether this name already means a module that is not in the folder."""
    found = sys.modules.get(name) or importlib.util.find_spec(name)
    origin = getattr(getattr(found, "__spec__", found), "origin", None) or ""
    return not (origin.startswith(f"{now.folder.home}/") or origin == "" and (now.folder.home / name).is_dir())


def load_file(path):
    """Run one file of the folder as a module, by where it is and not by what Python would find first."""
    path = now.folder.resolve(path)
    parts = path.relative_to(now.folder.home).with_suffix("").parts
    name = ".".join(parts)
    if is_known_elsewhere(parts[0]):
        name = f"{name}, the file"
    if name in sys.modules:
        return sys.modules[name]
    for end in range(1, len(parts)):
        importlib.import_module(".".join(parts[:end]))
    module = importlib.util.module_from_spec(describe_module(name, path))
    sys.modules[name] = module
    module.__spec__.loader.exec_module(module)
    return module
