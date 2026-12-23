"""Small file operations shared by several parts."""
import os
import tempfile
from pathlib import Path


def executable(path):
    return path.is_file() and os.access(path, os.X_OK)


def point(link, target):
    with tempfile.TemporaryDirectory(prefix=f'.{link.name}-', dir=link.parent) as directory:
        temp = Path(directory) / 'link'
        temp.symlink_to(os.path.relpath(target, link.parent))
        temp.replace(link)
