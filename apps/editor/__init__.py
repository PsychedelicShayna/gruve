"""A small Vim editor for Qt windows. README.md tells how to use it."""
from importlib import import_module

HOMES = {'CodeEditor': 'editor', 'EditorServices': 'services', 'LANGUAGES': 'languages', 'Language': 'languages',
         'Palette': 'colors'}
__all__ = list(HOMES)


def __getattr__(name):
    """Load Qt with the first use, so that a computer without it can still look at this package."""
    if name not in HOMES:
        raise AttributeError(f'module {__name__!r} has no attribute {name!r}')
    return getattr(import_module(f'.{HOMES[name]}', __name__), name)
