"""The editor with real Vim keys, set up for a GRUVE window."""
from pathlib import Path

from ..editor import EditorServices
from ...shape.filters import cleanup

# Pyright can read this one file, so it knows the function that the cleanup scripts call. It must not
# see anything else: no settings, prompts, keys or other scripts.
LIBRARIES = {'gruve/shape/filters/cleanup.py': Path(cleanup.__file__)}


def services(window):
    """What all editors in a window share: one Pyright, and a Neovim that is ready in advance."""
    return window.findChild(EditorServices) or EditorServices(libraries=LIBRARIES, parent=window)
