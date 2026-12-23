"""Where files live on disk.

The folder names are from before GRUVE. They stay for now, because an installed GRUVE finds its
settings, sign-ins and sockets under them, and so do the status bar and the local voices.
"""
import os
from pathlib import Path

PACKAGE = str(Path(__file__).resolve().parent / "python")
DICTATION = "bnuuy-stt"
SPEECH = "bnuuy-voice"
LISTENER = "eva-ears"


def python_path() -> str:
    """PYTHONPATH for programs we start that import this package too.

    Ours comes first, so that no other `gruve` is imported. An empty or relative entry would mean
    a folder below wherever they are started, so none is passed on.
    """
    others = [path for path in os.environ.get("PYTHONPATH", "").split(os.pathsep) if os.path.isabs(path) and path != PACKAGE]
    return os.pathsep.join([PACKAGE, *others])


def command_line(module: str) -> str:
    """How a person runs a module of ours from any folder, for messages."""
    import shlex
    return f"PYTHONPATH={shlex.quote(PACKAGE)} python3 -m {module}"


def _home(variable: str, default: str) -> Path:
    """A folder of the XDG base directory rules, by which an empty variable counts as unset."""
    return Path(os.environ.get(variable) or Path.home() / default)


def config_home() -> Path:
    return _home("XDG_CONFIG_HOME", ".config")


def data_home() -> Path:
    return _home("XDG_DATA_HOME", ".local/share")


def state_home() -> Path:
    return _home("XDG_STATE_HOME", ".local/state")


def cache_home() -> Path:
    return _home("XDG_CACHE_HOME", ".cache")


def runtime_folder(name: str) -> Path:
    """Where a service has its sockets."""
    return Path(os.environ.get("XDG_RUNTIME_DIR") or f"/tmp/{name}-{os.getuid()}") / name


def listener_home() -> Path:
    """The listener's settings, models, routes and sockets."""
    if value := os.environ.get("EVA_EARS_HOME"):
        return Path(value).expanduser()
    return data_home().expanduser() / LISTENER


def listener_settings() -> Path:
    return listener_home() / "eva-ears.toml"


def listener_options(settings: Path | None = None) -> list[str]:
    """How the listener is told its settings. It has built-in ones, but fails if a named file is missing."""
    settings = settings or listener_settings()
    return [] if settings == listener_settings() and not settings.is_file() else ["--config", str(settings)]


def listener_socket() -> Path:
    return listener_home() / "eva-ears.sock"
