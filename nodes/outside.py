"""What a file can use although it is not in its folder: the library, and Python's own and installed modules."""
import builtins
from collections import namedtuple
from functools import lru_cache
import importlib
import importlib.util
from pathlib import Path
import sys

from . import library, reader

LIBRARY_FILE = Path(library.__file__).resolve()
# A function that a node calls. `path` is a text for a file of the folder and a Path for any other, or None.
Found = namedtuple("Found", "path function")


def read_source(path):
    return reader.read(Path(path).read_text(encoding="utf-8"))


@lru_cache
def read_library():
    return read_source(LIBRARY_FILE)


def library_names():
    from . import __all__ as names
    return set(names)


def _inspect(name, value):
    import inspect
    kinds = "positional", "plain", "rest", "named", "others"
    try:
        parameters = tuple(
            reader.Parameter(one.name, kinds[one.kind], None if one.default is one.empty else repr(one.default), "")
            for one in inspect.signature(value).parameters.values())
    except (TypeError, ValueError):
        parameters = (reader.Parameter("value", "plain", None, ""),)
    return reader.Function(name, "function", parameters, inspect.getdoc(value) or "", 0, 0, 0, 0, ())


@lru_cache(maxsize=None)
def find_in_python(dotted):
    """A function of Python's own library or of an installed module, such as `textwrap.dedent`."""
    if "." not in dotted or hasattr(builtins, dotted.partition(".")[0]):
        value = builtins
        for name in dotted.split("."):
            value = getattr(value, name, None)
        return Found(None, _inspect(dotted, value)) if callable(value) else None
    module, _, name = dotted.rpartition(".")
    try:
        spec = importlib.util.find_spec(module)
        if spec and spec.origin and spec.origin.endswith(".py"):
            function = read_source(spec.origin).functions.get(name)
            if function:
                return Found(Path(spec.origin), function)
        if module.partition(".")[0] in sys.stdlib_module_names:
            value = getattr(importlib.import_module(module), name, None)
            return Found(None, _inspect(name, value)) if callable(value) else None
    except (ImportError, ValueError, OSError, reader.Refused):
        pass
    return None


@lru_cache(maxsize=None)
def is_known_to_python(name):
    """Whether `import name` already means something without our folder."""
    if name in sys.stdlib_module_names or name == "gruve":
        return True
    try:
        return importlib.util.find_spec(name) is not None
    except (ImportError, ValueError):
        return True
