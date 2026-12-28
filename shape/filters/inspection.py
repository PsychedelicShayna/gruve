"""Status-safe descriptions of the steps a recording actually uses."""
from functools import lru_cache
from pathlib import Path

from . import source_files
from .stages import Luna


def label(stage):
    """Identify the owner without publishing arguments or absolute paths."""
    if isinstance(stage, Path) and stage.parent.name != 'presets':
        return f'{stage.parent.name}/{stage.name}'
    return stage.name


@lru_cache(maxsize=256)
def _adapter(path, identity):
    # Cache only a provider and model, never source code, credentials or prompts.
    # Different file identities naturally invalidate the entry.
    try:
        if identity and source_files.python_script(path):
            info = source_files.model_info(source_files.read(path))
            if info:
                return info['provider'], info['model']
    except (OSError, TypeError, ValueError, RecursionError):
        pass
    return None


def describe(stage, identity):
    name = label(stage)
    if isinstance(stage, Luna):
        return dict(name=name, kind='luna', provider='openai', model='gpt-6-luna')
    if not isinstance(stage, Path):
        return dict(name=name, kind='builtin')
    if stage.suffix == '.action':
        return dict(name=name, kind='command')
    model = _adapter(stage, identity)
    if model:
        return dict(name=name, kind='provider', provider=model[0], model=model[1])
    return dict(name=name, kind='custom')
