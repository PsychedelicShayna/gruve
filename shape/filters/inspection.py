"""Status-safe descriptions of the steps a recording actually uses."""
from copy import deepcopy
from functools import lru_cache
from pathlib import Path

from . import source_files
from .stages import Luna, Program


def label(stage):
    """Identify the owner without publishing arguments or absolute paths."""
    if isinstance(stage, Path) and stage.parent.name != 'presets':
        return f'{stage.parent.name}/{stage.name}'
    return stage.name


# Reopening a large library visits the same paths in sorted order. Keep a
# bounded working set of small descriptions, never source text or prompts.
@lru_cache(maxsize=1024)
def _adapter(path, identity):
    # Cache only supported settings and the expected filename. A changed
    # file must never be remembered under another file's identity.
    if identity and source_files.python_script(path):
        source = source_files.read(path, expected=identity)
        info = source_files.model_info(source)
        if info:
            from ...post.files import references
            prompt = next((ref.path for ref in references(source) if ref.kind in ('local', 'prompt')),
                          path.with_suffix('.md').name)
            return info, prompt
    return None, None


def adapter(path, identity):
    info, prompt = _adapter(path, identity)
    return deepcopy(info), prompt


def describe(stage, identity):
    name = label(stage)
    if isinstance(stage, Program):
        return dict(name=name, kind="graph" if stage.graph else "function", providers=stage.providers)
    if isinstance(stage, Luna):
        return dict(name=name, kind='luna', provider='openai', model='gpt-6-luna')
    if not isinstance(stage, Path):
        return dict(name=name, kind='builtin')
    if stage.suffix == '.action':
        return dict(name=name, kind='command')
    try:
        info, _ = _adapter(stage, identity)
    except (OSError, TypeError, ValueError, RecursionError):
        info = None
    if info:
        return dict(name=name, kind='provider', provider=info['provider'], model=info['model'])
    return dict(name=name, kind='custom')
