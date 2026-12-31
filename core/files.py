"""Small file operations shared by several parts."""
from contextvars import ContextVar
import os
import tempfile
from pathlib import Path


# Only Studio's test worker supplies drafts. Context follows async tasks and to_thread.
prompt_drafts = ContextVar("prompt_drafts", default=None)


def read_prompt(path):
    pending = prompt_drafts.get()
    if pending and (target := Path(os.path.abspath(path))) in pending:
        return pending[target]
    return path.read_text(encoding="utf-8")


def executable(path):
    return path.is_file() and os.access(path, os.X_OK)


def point(link, target):
    with tempfile.TemporaryDirectory(prefix=f'.{link.name}-', dir=link.parent) as directory:
        temp = Path(directory) / 'link'
        temp.symlink_to(os.path.relpath(target, link.parent))
        temp.replace(link)


def save(path, text):
    """Replace a private file in one step, so that nobody reads half of it and a full disk keeps the old one."""
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    descriptor, name = tempfile.mkstemp(prefix=f'.{path.name}-', dir=path.parent)  # Only its owner can read it.
    try:
        with os.fdopen(descriptor, 'w', encoding='utf-8') as stream:
            stream.write(text)
        os.replace(name, path)
    except BaseException:
        os.unlink(name)
        raise
