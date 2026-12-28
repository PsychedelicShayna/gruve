"""The whole repository as one Python package.

Only this folder goes on PYTHONPATH. `gruve.hear.vad` is then `hear/vad.py`, and general
folder names such as `core` or `apps` never become importable for the programs we start.
"""
from pathlib import Path

__path__ = [str(Path(__file__).resolve().parents[2])]


def __getattr__(name):
    """`from gruve import *` gives what a node needs. It is loaded only when someone asks for it."""
    if name.startswith('__') and name != '__all__':
        raise AttributeError(name)
    from gruve.shape import nodes
    try:
        return getattr(nodes, name)
    except AttributeError:
        raise AttributeError(f'gruve has no {name!r}') from None
