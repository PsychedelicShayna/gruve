#!/usr/bin/env python3
"""Tiny readable i3 wrapper for eva-ears.

Default action:
  - if eva-ears is running: send SIGUSR1 to toggle muted/unmuted
  - if it is not running: start the active route, then start eva-ears

The active route is selected by routes/active.toml, usually through evaroute.
"""

from __future__ import annotations

import argparse
import os
import shutil
import signal
import socket
import subprocess
import sys
import time
import tomllib
from pathlib import Path
from typing import Any

import route_lib


DEFAULT_CONFIG_TOML = """\
[daemon]
binary = "{home}/.local/bin/eva-ears"
config = "{data}/eva-ears.toml"
source = "mic"
socket = "{data}/eva-ears.sock"
format = "jsonl"
pid_file = "{data}/eva-ears.pid"
route_pid_file = "{data}/route.pid"
state_file = "{data}/i3eva-state.toml"
log_file = "{data}/i3eva.log"
route_log_file = "{data}/route.log"
startup_timeout = 8.0

[sounds]
# Played when listening starts and stops. No sounds are included: put your own files here, or
# point these at any file the player can open. A file that does not exist means no sound.
enabled = true
start = "{data}/sounds/start_record.mp3"
stop = "{data}/sounds/stop_record.mp3"
player = "mpv"
player_args = [
  "--no-terminal",
  "--really-quiet",
  "--audio-display=no",
  "--force-window=no",
]
"""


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
    return route_lib.i3eva_config_path()


def ensure_config(path: Path) -> None:
    if path.exists():
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(DEFAULT_CONFIG_TOML, encoding="utf-8")


def load_config() -> dict[str, Any]:
    path = config_path()
    ensure_config(path)
    try:
        with path.open("rb") as f:
            return expand(tomllib.load(f))
    except tomllib.TOMLDecodeError as exc:
        raise RuntimeError(
            f"could not parse {path}: {exc}\n"
            f"regenerate it with: {Path(__file__).name} --write-default-config --force"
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


def pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def read_pid(path: Path) -> int:
    try:
        return int(path.read_text(encoding="utf-8").strip())
    except (FileNotFoundError, ValueError):
        return 0


def write_pid(path: Path, pid: int) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"{pid}\n", encoding="utf-8")


def state_path(config: dict[str, Any]) -> Path:
    return Path(table(config, "daemon").get("state_file") or route_lib.data_dir() / "i3eva-state.toml")


def read_state(config: dict[str, Any]) -> dict[str, Any]:
    return load_toml_or_empty(state_path(config))


def write_state(config: dict[str, Any], values: dict[str, Any]) -> None:
    path = state_path(config)
    path.parent.mkdir(parents=True, exist_ok=True)
    lines: list[str] = []
    for key, value in values.items():
        if isinstance(value, bool):
            rendered = "true" if value else "false"
        elif isinstance(value, int):
            rendered = str(value)
        else:
            rendered = repr(str(value))
        lines.append(f"{key} = {rendered}")
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def sound_path(config: dict[str, Any], name: str) -> Path:
    sounds = table(config, "sounds")
    return Path(str(sounds.get(name) or ""))


def play_sound(config: dict[str, Any], name: str) -> None:
    sounds = table(config, "sounds")
    if not bool(sounds.get("enabled", True)):
        return
    path = sound_path(config, name)
    if not path.is_file():
        return
    player = str(sounds.get("player") or "mpv")
    argv = [player, *[str(item) for item in sounds.get("player_args") or []], str(path)]
    if shutil.which(player) is None:
        return
    subprocess.Popen(
        argv,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )


def stop_process(pid: int, *, timeout: float = 3.0) -> None:
    if not pid_alive(pid):
        return
    try:
        os.killpg(pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    except PermissionError:
        os.kill(pid, signal.SIGTERM)
    except OSError:
        os.kill(pid, signal.SIGTERM)
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not pid_alive(pid):
            return
        time.sleep(0.05)
    if pid_alive(pid):
        try:
            os.killpg(pid, signal.SIGKILL)
        except OSError:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass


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


def daemon_paths(config: dict[str, Any]) -> tuple[Path, Path]:
    daemon = table(config, "daemon")
    return (
        Path(str(daemon.get("pid_file") or route_lib.data_dir() / "eva-ears.pid")),
        Path(str(daemon.get("route_pid_file") or route_lib.data_dir() / "route.pid")),
    )


def running(config: dict[str, Any]) -> tuple[int, int]:
    daemon_pid_file, route_pid_file = daemon_paths(config)
    daemon_pid = read_pid(daemon_pid_file)
    route_pid = read_pid(route_pid_file)
    return (
        daemon_pid if pid_alive(daemon_pid) else 0,
        route_pid if pid_alive(route_pid) else 0,
    )


def start(config: dict[str, Any]) -> int:
    daemon_pid, route_pid = running(config)
    if daemon_pid:
        print(f"eva-ears is already running pid={daemon_pid}")
        return 0

    route_lib.ensure_active_route()
    route, preset = route_lib.read_active_route()
    daemon = table(config, "daemon")
    socket_path = Path(str(daemon.get("socket") or route_lib.data_dir() / "eva-ears.sock"))
    route_log = Path(str(daemon.get("route_log_file") or route_lib.data_dir() / "route.log"))
    daemon_log = Path(str(daemon.get("log_file") or route_lib.data_dir() / "i3eva.log"))
    route_log.parent.mkdir(parents=True, exist_ok=True)
    daemon_log.parent.mkdir(parents=True, exist_ok=True)

    if route_pid:
        stop_process(route_pid)

    route_cmd = route_lib.route_command(route, preset, socket_path)
    env = dict(os.environ)
    env["EVA_EARS_HOME"] = str(route_lib.data_dir())
    with route_log.open("a", encoding="utf-8") as log:
        route_proc = subprocess.Popen(
            route_cmd,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
            text=True,
            start_new_session=True,
            env=env,
        )

    try:
        wait_for_socket(socket_path, route_proc, float(daemon.get("startup_timeout") or 8.0))
    except Exception:
        stop_process(route_proc.pid)
        raise

    binary = str(daemon.get("binary") or "eva-ears")
    daemon_cmd = [
        binary,
        "--config",
        str(daemon.get("config") or route_lib.data_dir() / "eva-ears.toml"),
        "--source",
        str(daemon.get("source") or "mic"),
        "--output",
        f"unix:{socket_path}",
        "--format",
        str(daemon.get("format") or "jsonl"),
    ]
    with daemon_log.open("a", encoding="utf-8") as log:
        daemon_proc = subprocess.Popen(
            daemon_cmd,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=log,
            text=True,
            start_new_session=True,
            env=env,
        )

    daemon_pid_file, route_pid_file = daemon_paths(config)
    write_pid(daemon_pid_file, daemon_proc.pid)
    write_pid(route_pid_file, route_proc.pid)
    write_state(
        config,
        {
            "daemon_pid": daemon_proc.pid,
            "route_pid": route_proc.pid,
            "muted": False,
            "route": route.route_id,
            "preset": preset,
            "socket": str(socket_path),
        },
    )
    play_sound(config, "start")
    print(f"started eva-ears pid={daemon_proc.pid} route={route.route_id}:{preset}")
    return 0


def stop(config: dict[str, Any], *, sound: bool = True) -> int:
    daemon_pid, route_pid = running(config)
    if daemon_pid:
        stop_process(daemon_pid)
    if route_pid:
        stop_process(route_pid)
    daemon_pid_file, route_pid_file = daemon_paths(config)
    for path in (daemon_pid_file, route_pid_file):
        try:
            path.unlink()
        except FileNotFoundError:
            pass
    state = read_state(config)
    socket = Path(str(state.get("socket") or table(config, "daemon").get("socket") or ""))
    if socket.name:
        try:
            socket.unlink()
        except FileNotFoundError:
            pass
    write_state(config, {"daemon_pid": 0, "route_pid": 0, "muted": False})
    if sound and (daemon_pid or route_pid):
        play_sound(config, "stop")
    print("stopped eva-ears" if daemon_pid or route_pid else "eva-ears is not running")
    return 0


def toggle(config: dict[str, Any]) -> int:
    daemon_pid, _ = running(config)
    if not daemon_pid:
        return start(config)
    state = read_state(config)
    muted = not bool(state.get("muted", False))
    os.kill(daemon_pid, signal.SIGUSR1)
    state["daemon_pid"] = daemon_pid
    state["muted"] = muted
    write_state(config, state)
    play_sound(config, "stop" if muted else "start")
    print(f"eva-ears {'muted' if muted else 'unmuted'} pid={daemon_pid}")
    return 0


def status(config: dict[str, Any]) -> int:
    daemon_pid, route_pid = running(config)
    state = read_state(config)
    route_text = "unknown"
    try:
        route, preset = route_lib.read_active_route()
        route_text = f"{route.route_id}:{preset}"
    except Exception:
        pass
    print(f"daemon: {'running pid=' + str(daemon_pid) if daemon_pid else 'stopped'}")
    print(f"route: {'running pid=' + str(route_pid) if route_pid else 'stopped'}")
    print(f"muted: {bool(state.get('muted', False)) if daemon_pid else False}")
    print(f"active-route: {route_text}")
    return 0


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Start/stop/toggle eva-ears from i3 using the active route.",
        epilog=(
            "Examples:\n"
            "  i3eva.py              # start if stopped, otherwise toggle mute\n"
            "  i3eva.py --status\n"
            "  i3eva.py --restart\n"
            "  i3eva.py --print-default-config > ~/.local/share/eva-ears/i3eva.toml"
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
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    if ns.print_default_config:
        print(DEFAULT_CONFIG_TOML, end="")
        return 0
    if ns.write_default_config:
        path = config_path()
        if path.exists() and not ns.force:
            raise FileExistsError(f"not overwriting {path}; pass --force to replace it")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(DEFAULT_CONFIG_TOML, encoding="utf-8")
        print(f"wrote {path}")
        return 0

    config = load_config()
    if ns.status:
        return status(config)
    if ns.restart:
        stop(config, sound=False)
        return start(config)
    if ns.stop:
        return stop(config)
    if ns.start:
        return start(config)
    return toggle(config)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        eprint("i3eva.py: command failed")
        eprint("")
        eprint("what failed:")
        eprint(f"  {exc}")
        eprint("")
        eprint("what you can try:")
        eprint("  ~/.local/share/eva-ears/i3eva.py --status")
        eprint("  ~/.local/bin/evaroute --list")
        eprint("  ~/.local/share/eva-ears/i3eva.py --write-default-config --force")
        raise SystemExit(1)
