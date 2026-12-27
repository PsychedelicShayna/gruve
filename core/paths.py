"""Where files live on disk.

The socket names remain stable for already running bars, sounds and voice services.
Persistent files use GRUVE. A pre-migration installation keeps using its entire old
root until an explicit move, even when other GRUVE applications have created folders.
"""
import os
from pathlib import Path

PACKAGE = str(Path(__file__).resolve().parent / "python")
DICTATION = "bnuuy-stt"  # Runtime protocol and historical folder name.
GRUVE = "gruve"
SPEECH = "bnuuy-voice"
LISTENER = "gruve/listener"
# Temporary: what an installation from before GRUVE has on disk. Used only while the folder above has no models:
# the listener's own commands can create that folder before anything has been moved to it.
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


_SETTINGS = ("keys", "presets", "config.toml", "active-preset", "input-methods")
_DATA = ("auth.json", "models", "silero-v6.2.onnx")
_STATE = ("selection.json", "dictations.json", "recordings", "last-transcript.txt")


def _populated(folder, markers):
    return any(os.path.lexists(folder / name) for name in markers)


def _dictation(home: Path, markers, destination: str = GRUVE) -> Path:
    old, new = home / DICTATION, home / destination
    # A link to a user's own settings repo is not a migration. The two
    # names must actually refer to the same folder. An empty lock directory
    # left behind by an older program must not hide newer sign-ins.
    if not old.is_dir() or (new.is_dir() and old.samefile(new)):
        return new
    if _populated(new, markers) and not _populated(old, markers):
        return new
    return old


def check_installation():
    for home, destination, markers in ((config_home(), GRUVE, _SETTINGS),
                                       (data_home(), GRUVE, _DATA),
                                       (state_home(), "gruve/dictation", _STATE)):
        old, new = home / DICTATION, home / destination
        if (old.is_dir() and new.is_dir() and not old.samefile(new)
                and _populated(old, markers) and _populated(new, markers)):
            raise ValueError(f"Dictation files in both {old} and {new}. Run gruve migrate to check for conflicts.")


def settings_folder() -> Path:
    return _dictation(config_home(), _SETTINGS)


def data_folder() -> Path:
    return _dictation(data_home(), _DATA)


def state_folder() -> Path:
    return _dictation(state_home(), _STATE, "gruve/dictation")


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
    return old if old.is_dir() and not (folder / "models").exists() else folder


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
    usual = [listener_home() / name for name in ("listener.toml", f"{OLD_LISTENER}.toml")]  # Settings may name either.
    return [] if settings in usual and not settings.is_file() else ["--config", str(settings)]


def listener_socket() -> Path:
    return listener_home() / "listener.sock"
