"""The settings file."""
import os
from pathlib import Path
import tomllib


def config_path() -> Path:
    return Path(os.environ.get('XDG_CONFIG_HOME') or Path.home() / '.config') / 'bnuuy-stt/config.toml'


def load_config(path):
    """config.toml holds engine, sound and sign-in settings only; delivery lives in the filesystem."""
    config = {}
    if path.exists():
        with path.open('rb') as f:
            config = tomllib.load(f)
    config.setdefault('engines', {})
    return config
