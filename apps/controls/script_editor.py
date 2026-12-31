"""The editor with real Vim keys, set up for a GRUVE window."""
from pathlib import Path

from ..editor import EditorServices
from ...shape.filters import cleanup

# Expose only public library definitions to Pyright. Never bind the user's configuration folder.
LIBRARIES = {f'gruve/shape/filters/{name}.py': Path(cleanup.__file__).with_name(name + '.py')
             for name in ('cleanup', 'prelude')}
_POST = Path(cleanup.__file__).resolve().parents[2] / 'post'
LIBRARIES.update({f'gruve/post/{file}.py': _POST / f'{file}.py'
                  for file in ('__init__', 'transcript', 'conversation', 'endpoints', 'judges', 'prompts', 'signature',
                               'diagram', 'runtime', 'models', 'concurrent')})


def services(window):
    """What all editors in a window share: one Pyright, and a Neovim that is ready in advance."""
    return window.findChild(EditorServices) or EditorServices(libraries=LIBRARIES, parent=window)
