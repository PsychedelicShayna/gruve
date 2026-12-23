"""Start and stop the listener together with the route that handles its phrases.

By default this starts them, or mutes and unmutes the listener if it is running. The route is the
one chosen with `gruve listen route`.
"""

from __future__ import annotations

import argparse
import fcntl
import os
import shutil
import signal
import socket
import subprocess
import sys
import time
import tomllib
from contextlib import contextmanager
from pathlib import Path
from typing import Any, Iterator

from . import routes as route_lib
from ...core.files import save
from ...core.paths import OLD_LISTENER, listener_options, listener_socket, python_path
from ...core.process import Started, detach, installed, processor_time, refuse_in_test, remember
from ...hear.stuck import Watch


# How long the route may take, once the listener has ended, for what it has received. Waiting for a server, it shows no
# progress; the longest that a route itself waits for a silent server is 180 s (converse/chat.py).
ROUTE_LIMIT = 200
# A second --stop ends both at once. Presses closer together than this many seconds count as one,
# so neither a bouncing key nor one held down throws speech away.
PRESS_GAP = 1.0

DEFAULT_CONFIG = Path(__file__).with_name("listen.toml")


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


def table(config: dict[str, Any], name: str) -> dict[str, Any]:
    value = config.get(name)
    return value if isinstance(value, dict) else {}


def expand(value: Any) -> Any:
    if isinstance(value, str):
        return route_lib.expand(value)
    if isinstance(value, list):
        return [expand(item) for item in value]
    if isinstance(value, dict):
        return {key: expand(item) for key, item in value.items()}
    return value


def config_path() -> Path:
    return route_lib.settings_path()


def ensure_config(path: Path) -> None:
    if path.exists():
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(DEFAULT_CONFIG, path)


def load_config() -> dict[str, Any]:
    path = config_path()
    ensure_config(path)
    try:
        with path.open("rb") as f:
            return expand(tomllib.load(f))
    except tomllib.TOMLDecodeError as exc:
        raise RuntimeError(
            f"could not parse {path}: {exc}\n"
            "regenerate it with: gruve listen --write-default-config --force"
        ) from exc


def load_toml_or_empty(path: Path) -> dict[str, Any]:
    try:
        with path.open("rb") as f:
            data = tomllib.load(f)
    except FileNotFoundError:
        return {}
    except tomllib.TOMLDecodeError:
        return {}
    return data if isinstance(data, dict) else {}


def read_process(path: Path) -> Started | None:
    """The process in this file, if it still runs. A leftover file can name another program's number by now."""
    try:
        pid, born = map(int, path.read_text(encoding="utf-8").split())
        process = Started(pid, born)
    except (FileNotFoundError, ValueError):
        return None
    return process if process.alive() else None


def write_process(path: Path, process: Started) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"{process.pid} {process.born}\n", encoding="utf-8")


def state_path(config: dict[str, Any]) -> Path:
    return Path(table(config, "daemon").get("state_file") or route_lib.data_dir() / "listen-state.toml")


def read_state(config: dict[str, Any]) -> dict[str, Any]:
    return load_toml_or_empty(state_path(config))


def write_state(config: dict[str, Any], values: dict[str, Any]) -> None:
    lines: list[str] = []
    for key, value in values.items():
        if isinstance(value, bool):
            rendered = "true" if value else "false"
        elif isinstance(value, int):
            rendered = str(value)
        else:
            rendered = repr(str(value))
        lines.append(f"{key} = {rendered}")
    save(state_path(config), "\n".join(lines) + "\n")  # Another --stop may be reading it.


@contextmanager
def changing(config: dict[str, Any], *, wait: bool = True) -> Iterator[bool]:
    """Keep other commands from starting the listener or changing its files meanwhile.

    Without `wait` it says False if another command is doing that right now. A stop holds this only
    while it reads or writes the files, not while the listener finishes, so another one can end that.
    """
    with locked(config, ".lock", fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB)) as free:
        yield free


@contextmanager
def locked(config: dict[str, Any], suffix: str, how: int) -> Iterator[bool]:
    path = state_path(config).with_suffix(suffix)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a") as lock:
        try:
            fcntl.flock(lock, how)
        except BlockingIOError:
            yield False
            return
        yield True


def finishing(config: dict[str, Any]) -> bool:
    """Whether a stop is waiting for the last words. One that was itself ended does not count."""
    with locked(config, ".finishing", fcntl.LOCK_EX | fcntl.LOCK_NB) as free:
        return not free


def play_sound(config: dict[str, Any], name: str) -> None:
    sounds = table(config, "sounds")
    if not bool(sounds.get("enabled", True)):
        return
    path = Path(str(sounds.get(name) or ""))
    if not path.is_file():
        return
    player = str(sounds.get("player") or "mpv")
    argv = [player, *[str(item) for item in sounds.get("player_args") or []], str(path)]
    if shutil.which(player) is None:
        return
    detach(argv)


def stop_process(process: Started, *, timeout: float = 3.0, listener: bool = False) -> bool:
    """Ask it to end, and kill it after `timeout` seconds; says whether it ended by itself.

    A `listener` may take as long as it makes progress instead (hear/stuck.py).
    """
    if not process.alive():
        return True
    try:
        process.send_group(signal.SIGTERM)
    except ProcessLookupError:
        return True
    except OSError:
        process.send(signal.SIGTERM)
    watch, deadline = Watch(), time.monotonic() + timeout
    while process.alive():
        if watch.stuck(processor_time(process.pid)) if listener else time.monotonic() >= deadline:
            break
        time.sleep(0.05)
    else:
        return True
    try:
        process.send_group(signal.SIGKILL)
    except OSError:
        try:
            process.send(signal.SIGKILL)
        except OSError:
            pass
    return False


def stop_child(proc: subprocess.Popen[str] | None, *, group: bool = False) -> None:
    """End a program that we started ourselves; with `group` also what it has started.

    Only a program with a session of its own has a group of its own.
    """
    if proc is None or not group and proc.poll() is not None:
        return

    def send(number: int) -> bool:
        """Says whether anything is left to receive it."""
        try:
            proc.started.send_group(number) if group else proc.send_signal(number)
        except ProcessLookupError:
            return False
        return proc.returncode is None or group

    deadline = time.monotonic() + 2
    left = send(signal.SIGTERM)
    while left and time.monotonic() < deadline:
        time.sleep(0.02)
        proc.poll()
        left = send(0)  # The group can outlive the program that it is named after.
    if left:
        send(signal.SIGKILL)
    proc.wait(timeout=2)


def wait_for_socket(path: Path, route_proc: subprocess.Popen[str], timeout: float) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if route_proc.poll() is not None:
            raise RuntimeError(f"route process exited early with status {route_proc.returncode}")
        if path.exists():
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                try:
                    probe.connect(str(path))
                    return
                except OSError:
                    pass
        time.sleep(0.05)
    raise TimeoutError(f"route did not create socket in {timeout:.1f}s: {path}")


def finish_route(path: Path, limit: float) -> bool:
    """Wait until a route has handled everything it received; says whether it did within `limit`.

    A route that stays (`forever`) takes one connection after another, and each only once it is
    done with the last. So an empty connection made now is closed when all speech before it has
    been handled. A route that hands phrases to another one waits for that one first.
    """
    deadline = time.monotonic() + limit
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as last:
        while (left := deadline - time.monotonic()) > 0:
            last.settimeout(left)
            try:
                last.connect(str(path))
                last.shutdown(socket.SHUT_WR)
                last.settimeout(max(0.01, deadline - time.monotonic()))
                last.recv(1)
                return True
            except BlockingIOError:  # Too many are waiting to connect.
                time.sleep(0.05)
            except ConnectionError:  # The route has ended.
                return True
            except OSError:  # Out of time, or there is no way to tell.
                return False
    return False


def daemon_paths(config: dict[str, Any]) -> tuple[Path, Path]:
    daemon = table(config, "daemon")
    return (
        Path(str(daemon.get("pid_file") or route_lib.data_dir() / "listener.pid")),
        Path(str(daemon.get("route_pid_file") or route_lib.data_dir() / "route.pid")),
    )


def running(config: dict[str, Any]) -> tuple[Started | None, Started | None]:
    daemon_pid_file, route_pid_file = daemon_paths(config)
    return read_process(daemon_pid_file), read_process(route_pid_file)


START_CHECK = 0.3  # seconds
FINISHING = "the listener is finishing what it has recorded; --stop again ends it now"


def start(config: dict[str, Any]) -> int:
    with changing(config):
        return start_now(config)


def start_now(config: dict[str, Any]) -> int:
    daemon_process, route_process = running(config)
    if daemon_process:
        print(f"the listener is already running pid={daemon_process.pid}")
        return 0
    if route_process and finishing(config):  # The route still has the last words to handle.
        print(FINISHING)
        return 0

    route_lib.ensure_active_route()
    route, preset = route_lib.read_active_route()
    daemon = table(config, "daemon")
    binary = str(daemon.get("binary") or installed("gruve-listen", OLD_LISTENER))
    source = str(daemon.get("source") or "mic")
    refuse_in_test(binary, route_lib.data_dir(), source=source)
    socket_path = Path(str(daemon.get("socket") or listener_socket()))
    route_log = Path(str(daemon.get("route_log_file") or route_lib.data_dir() / "route.log"))
    daemon_log = Path(str(daemon.get("log_file") or route_lib.data_dir() / "listen.log"))
    route_log.parent.mkdir(parents=True, exist_ok=True)
    daemon_log.parent.mkdir(parents=True, exist_ok=True)

    if route_process:
        stop_process(route_process)

    route_cmd = route_lib.route_command(route, preset, socket_path)
    env = dict(os.environ)
    env["GRUVE_LISTENER_HOME"] = str(route_lib.data_dir())
    env["PYTHONPATH"] = python_path()  # Our own routes are modules of this package.
    with route_log.open("a", encoding="utf-8") as log:
        route_proc = remember(subprocess.Popen(
            route_cmd,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
            text=True,
            start_new_session=True,
            env=env,
        ))

    daemon_pid_file, route_pid_file = daemon_paths(config)
    state = {"daemon_pid": 0, "route_pid": route_proc.pid, "muted": False, "route": route.route_id,
             "preset": preset, "socket": str(socket_path)}
    daemon_proc: subprocess.Popen[str] | None = None
    try:  # Each is written down at once: if this command is ended, a stop can still find them.
        write_process(route_pid_file, route_proc.started)
        write_state(config, state)
        try:
            wait_for_socket(socket_path, route_proc, float(daemon.get("startup_timeout") or 8.0))
        except (RuntimeError, TimeoutError) as exc:
            raise RuntimeError(f"{route.route_id}: {exc}; {route_log} says why") from None
        daemon_cmd = [
            binary,
            *listener_options(Path(str(daemon["config"])) if daemon.get("config") else None),
            "--source",
            source,
            "--output",
            f"unix:{socket_path}",
            "--format",
            str(daemon.get("format") or "jsonl"),
        ]
        with daemon_log.open("a", encoding="utf-8") as log:
            daemon_proc = remember(subprocess.Popen(
                daemon_cmd,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=log,
                text=True,
                start_new_session=True,
                env=env,
            ))
        write_process(daemon_pid_file, daemon_proc.started)
        write_state(config, {**state, "daemon_pid": daemon_proc.pid})
        try:  # Wrong settings end it at once. A missing microphone shows only after the models have loaded.
            daemon_proc.wait(START_CHECK)
            raise RuntimeError(f"the listener ended at once; {daemon_log} says why")
        except subprocess.TimeoutExpired:
            pass
    except BaseException:
        stop_child(daemon_proc, group=True)
        stop_child(route_proc, group=True)
        forget(config)
        raise
    play_sound(config, "start")
    print(f"started the listener pid={daemon_proc.pid} route={route.route_id}:{preset}")
    return 0


def forget(config: dict[str, Any], **left: Any) -> None:
    for path in daemon_paths(config):
        path.unlink(missing_ok=True)
    write_state(config, {"daemon_pid": 0, "route_pid": 0, "muted": False, **left})


def pressed_again(config: dict[str, Any], state: dict[str, Any]) -> bool | None:
    """Note that --stop was pressed; says whether it was before, or None if too short ago to count."""
    now, before = int(time.monotonic() * 1000), state.get("stop_pressed")
    write_state(config, {**state, "stop_pressed": now})
    if not isinstance(before, int):
        return False
    return None if now - before < PRESS_GAP * 1000 else True


def stop(config: dict[str, Any], *, sound: bool = True, pressed: bool = False, restart: int = 0) -> bool:
    """Says whether this command stopped the listener, and not another one while this one waited.

    `restart` is the PID of the command that will start it again. The last command counts: a later
    stop leaves 0 there, and a later restart its own PID, whichever of them finishes first.
    """
    with locked(config, ".finishing", fcntl.LOCK_SH):
        return stop_now(config, sound, pressed, restart)


def stop_now(config: dict[str, Any], sound: bool, pressed: bool, restart: int) -> bool:
    with changing(config):  # A listener that is being started right now is stopped too.
        daemon_process, route_process = running(config)
        state = read_state(config)
        again = pressed_again(config, state) if pressed and (daemon_process or route_process) else False
        if again:
            # Like the dictation controller's cancel: nothing more is delivered. A command that is
            # still waiting sees from the state that it has nothing left to do.
            write_state(config, {"daemon_pid": 0, "route_pid": 0, "muted": False})
        write_state(config, {**read_state(config), "restart": restart})
    ours = 0 if again else state.get("daemon_pid")
    socket = Path(str(state.get("socket") or table(config, "daemon").get("socket") or ""))

    def replaced() -> bool:
        return read_state(config).get("daemon_pid") != ours

    if pressed and not again and (daemon_process or route_process):
        print(FINISHING, flush=True)
    if again is None:
        return False
    if again:
        for process in filter(None, (daemon_process, route_process)):
            stop_process(process, timeout=0)
        eprint("the listener was ended before it had finished; the end may be missing")
    else:
        if daemon_process and not stop_process(daemon_process, listener=True):
            if not replaced():
                eprint("the listener did not finish and was ended; the last words may be missing")
        if route_process and not replaced():
            if not finish_route(socket, ROUTE_LIMIT) and route_process.alive():
                eprint("the route did not finish and was ended; the last words may be missing")
            stop_process(route_process)
    with changing(config):
        if replaced():  # The files belong to another command or a new session by now.
            print("another command has stopped the listener")
            return False
        if socket.name:
            socket.unlink(missing_ok=True)
        forget(config, restart=read_state(config).get("restart", 0))
    if sound and (daemon_process or route_process):
        play_sound(config, "stop")
    print("stopped the listener" if daemon_process or route_process else "the listener is not running")
    return True


def toggle(config: dict[str, Any]) -> int:
    with changing(config, wait=False) as free:
        if free:
            return toggle_now(config)
    print("the listener is being started or stopped")  # The key bounced, or was pressed again too soon.
    return 0


def toggle_now(config: dict[str, Any]) -> int:
    daemon_process, _ = running(config)
    if not daemon_process:
        return start_now(config)
    state = read_state(config)
    muted = not bool(state.get("muted", False))
    daemon_process.send(signal.SIGUSR1)
    state["daemon_pid"] = daemon_process.pid
    state["muted"] = muted
    write_state(config, state)
    play_sound(config, "stop" if muted else "start")
    print(f"listener {'muted' if muted else 'unmuted'} pid={daemon_process.pid}")
    return 0


def status(config: dict[str, Any]) -> int:
    daemon_process, route_process = running(config)
    state = read_state(config)
    route_text = "unknown"
    try:
        route, preset = route_lib.read_active_route()
        route_text = f"{route.route_id}:{preset}"
    except Exception:
        pass
    print(f"daemon: {'running pid=' + str(daemon_process.pid) if daemon_process else 'stopped'}")
    if (daemon_process or route_process) and "stop_pressed" in state:
        print(FINISHING)
    print(f"route: {'running pid=' + str(route_process.pid) if route_process else 'stopped'}")
    print(f"muted: {bool(state.get('muted', False)) if daemon_process else False}")
    print(f"active-route: {route_text}")
    return 0


def restart(config: dict[str, Any]) -> int:
    stop(config, sound=False, restart=os.getpid())
    with changing(config):
        if read_state(config).get("restart") == os.getpid():
            return start_now(config)
    print("another command came after this restart")
    return 0


def parse_args(arguments: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="gruve listen",
        description="Start the listener with the chosen route, or mute and unmute it if it runs.",
        epilog=(
            "Examples:\n"
            "  gruve listen              # start if stopped, otherwise toggle mute\n"
            "  gruve listen --status\n"
            "  gruve listen --restart\n"
            "  gruve listen route --help # choose what happens with the phrases"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--start", action="store_true")
    parser.add_argument("--stop", action="store_true")
    parser.add_argument("--restart", action="store_true")
    parser.add_argument("--status", action="store_true")
    parser.add_argument("--print-default-config", action="store_true")
    parser.add_argument("--write-default-config", action="store_true")
    parser.add_argument("--force", action="store_true")
    return parser.parse_args(arguments)


def main(arguments: list[str]) -> int:
    ns = parse_args(arguments)
    if ns.print_default_config:
        print(DEFAULT_CONFIG.read_text(encoding="utf-8"), end="")
        return 0
    if ns.write_default_config:
        path = config_path()
        if path.exists() and not ns.force:
            raise FileExistsError(f"not overwriting {path}; pass --force to replace it")
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(DEFAULT_CONFIG, path)
        print(f"wrote {path}")
        return 0

    config = load_config()
    if ns.status:
        return status(config)
    if ns.restart:
        return restart(config)
    if ns.stop:
        stop(config, pressed=True)
        return 0
    if ns.start:
        return start(config)
    return toggle(config)
