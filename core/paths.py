"""Where files live on disk.

The first two folder names are from before GRUVE. They stay for now, because an installed GRUVE finds
its settings, sign-ins and sockets under them, and so do the status bar and the local voices.
"""
import os
from pathlib import Path

PACKAGE = str(Path(__file__).resolve().parent / "python")
DICTATION = "bnuuy-stt"
SPEECH = "bnuuy-voice"
LISTENER = "gruve/listener"
# Temporary: what an installation from before GRUVE has on disk. Used only while the folder above does not exist.
OLD_LISTENER = "eva-ears"  # The folder, the program, and its settings with .toml.
OLD_LISTEN_SETTINGS = "i3eva.toml"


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
    if value := os.environ.get("GRUVE_LISTENER_HOME"):
        return Path(value).expanduser()
    folder, old = (data_home().expanduser() / name for name in (LISTENER, OLD_LISTENER))
    return old if old.is_dir() and not folder.is_dir() else folder


def listener_environment() -> list[str]:
    """To put before the listener's command: it knows only the new folder."""
    home = listener_home()
    return [] if home == data_home().expanduser() / LISTENER else ["env", f"GRUVE_LISTENER_HOME={home}"]


def _settings(name: str, old_name: str) -> Path:
    path, old = listener_home() / name, listener_home() / old_name
    return old if old.is_file() and not path.is_file() else path


def listener_settings() -> Path:
    """What the listener itself reads."""
    return _settings("listener.toml", f"{OLD_LISTENER}.toml")


def listen_settings() -> Path:
    """How `gruve listen` starts it."""
    return _settings("listen.toml", OLD_LISTEN_SETTINGS)


def listener_options(settings: Path | None = None) -> list[str]:
    """How the listener is told its settings. It has built-in ones, but fails if a named file is missing."""
    settings = settings or listener_settings()
    return [] if settings == listener_settings() and not settings.is_file() else ["--config", str(settings)]


def listener_socket() -> Path:
    return listener_home() / "listener.sock"
