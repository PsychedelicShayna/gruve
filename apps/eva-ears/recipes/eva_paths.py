from __future__ import annotations

import os
from pathlib import Path


def data_dir() -> Path:
    if value := os.environ.get("EVA_EARS_HOME"):
        return Path(value).expanduser()
    if value := os.environ.get("XDG_DATA_HOME"):
        return Path(value).expanduser() / "eva-ears"
    return Path.home() / ".local/share/eva-ears"


def default_socket() -> str:
    return str(data_dir() / "eva-ears.sock")


def default_model_config() -> Path:
    return data_dir() / "recipes/eva-models.toml"
