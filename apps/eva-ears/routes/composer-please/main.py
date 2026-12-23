#!/usr/bin/env python3
"""Launch the route-local Composer Please helper.

The eva-ears daemon already writes transcript JSONL to the socket path passed
by i3eva.py. This wrapper only adapts the existing route launcher to the Go
helper and, when configured, starts a fallback route on a private socket.
"""

from __future__ import annotations

import argparse
import json
import os
import signal
import socket
import subprocess
import sys
import time
import tomllib
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

import route_lib  # noqa: E402


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


def expand(value: Any) -> Any:
    if isinstance(value, str):
        return route_lib.expand(value).replace("{route}", str(Path(__file__).resolve().parent))
    if isinstance(value, list):
        return [expand(item) for item in value]
    if isinstance(value, dict):
        return {key: expand(item) for key, item in value.items()}
    return value


def load_toml(path: Path) -> dict[str, Any]:
    with path.open("rb") as f:
        data = tomllib.load(f)
    return expand(data if isinstance(data, dict) else {})


def table(config: dict[str, Any], name: str) -> dict[str, Any]:
    value = config.get(name)
    return value if isinstance(value, dict) else {}


def parse_route_spec(spec: str) -> tuple[str, str]:
    route_id, _, preset = spec.partition(":")
    return route_id, preset or "default"


def find_route(route_id: str) -> route_lib.Route:
    for route in route_lib.discover_routes():
        if route.route_id == route_id:
            return route
    raise KeyError(f"fallback route {route_id!r} was not found")


def wait_for_socket(path: Path, proc: subprocess.Popen[str], timeout: float = 8.0) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if proc.poll() is not None:
            raise RuntimeError(f"fallback route exited early with status {proc.returncode}")
        if path.exists():
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as probe:
                try:
                    probe.connect(str(path))
                    return
                except OSError:
                    pass
        time.sleep(0.05)
    raise TimeoutError(f"fallback route did not create socket: {path}")


def start_fallback(spec: str, socket_path: Path) -> subprocess.Popen[str] | None:
    spec = spec.strip()
    if not spec:
        return None
    route_id, preset = parse_route_spec(spec)
    route = find_route(route_id)
    cmd = route_lib.route_command(route, preset, socket_path)
    env = dict(os.environ)
    env["EVA_EARS_HOME"] = str(route_lib.data_dir())
    proc = subprocess.Popen(
        cmd,
        stdin=subprocess.DEVNULL,
        stdout=sys.stderr,
        stderr=sys.stderr,
        text=True,
        env=env,
    )
    wait_for_socket(socket_path, proc)
    return proc


def stop_process(proc: subprocess.Popen[str] | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=2)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=2)


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="eva-ears route wrapper for the Composer Please voice pager.",
    )
    parser.add_argument("--socket", required=True)
    parser.add_argument("--config", default=str(Path(__file__).with_name("config.toml")))
    parser.add_argument("--binary", default=str(Path(__file__).with_name("composer-please")))
    parser.add_argument("--fallback-route", default="dictation:paste")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    route_dir = Path(__file__).resolve().parent
    config_path = Path(route_lib.expand(ns.config)).expanduser()
    binary = Path(route_lib.expand(ns.binary)).expanduser()
    if not binary.exists():
        raise FileNotFoundError(
            f"{binary} does not exist; build it with: (cd {route_dir} && go build -o composer-please .)"
        )

    config = load_toml(config_path)
    agent = table(config, "agent")
    window = table(config, "window")
    state = table(config, "state")
    state_dir = Path(str(state.get("dir") or route_lib.data_dir() / "composer-please"))
    state_dir.mkdir(parents=True, exist_ok=True)

    fallback_proc: subprocess.Popen[str] | None = None
    fallback_socket = state_dir / "fallback.sock"
    try:
        try:
            fallback_socket.unlink()
        except FileNotFoundError:
            pass
        fallback_proc = start_fallback(ns.fallback_route, fallback_socket) if ns.fallback_route else None

        argv_json = json.dumps([str(item) for item in agent.get("argv") or []])
        helper_cmd = [
            str(binary),
            "--socket",
            str(Path(ns.socket)),
            "--control-socket",
            str(state_dir / "control.sock"),
            "--fallback-socket",
            str(fallback_socket if fallback_proc else ""),
            "--agent-argv-json",
            argv_json,
            "--agent-cwd",
            str(agent.get("cwd") or str(Path.home())),
            "--client-name",
            str(agent.get("client_name") or "eva-composer-please"),
            "--alacritty",
            str(window.get("alacritty") or "alacritty"),
            "--window-title",
            str(window.get("title") or "eva composer please"),
        ]
        proc = subprocess.Popen(helper_cmd)

        def forward_signal(signum: int, _frame: object) -> None:
            if proc.poll() is None:
                proc.send_signal(signum)

        signal.signal(signal.SIGTERM, forward_signal)
        signal.signal(signal.SIGINT, forward_signal)
        return proc.wait()
    finally:
        stop_process(fallback_proc)
        try:
            fallback_socket.unlink()
        except FileNotFoundError:
            pass


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        eprint("composer-please route failed")
        eprint("")
        eprint("what failed:")
        eprint(f"  {exc}")
        eprint("")
        eprint("what you can try:")
        eprint("  cd ~/.local/share/eva-ears/routes/composer-please && go build -o composer-please .")
        eprint("  evaroute --set composer-please:default")
        eprint("  ~/.local/share/eva-ears/i3eva.py --restart")
        raise SystemExit(1)
