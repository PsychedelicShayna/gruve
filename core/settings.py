"""The settings file."""
from pathlib import Path
import tomllib

from .paths import settings_folder


def config_path() -> Path:
    return settings_folder() / 'config.toml'


def load_config(path):
    """config.toml holds engine, sound and sign-in settings only; delivery lives in the filesystem."""
    config = {}
    if path.exists():
        with path.open('rb') as f:
            config = tomllib.load(f)
    config.setdefault('engines', {})
    return config
