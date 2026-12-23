"""Start the agent pager, and the route that gets what is said while the pager is hidden."""
from __future__ import annotations

import argparse
import json
import os
import signal
import subprocess
import sys
from pathlib import Path

from ..acp import chosen_agent
from ...core.paths import listener_home
from ...service.listen import routes as route_lib
from ...service.listen.session import wait_for_socket


def parse_route_spec(spec: str) -> tuple[str, str]:
    route_id, _, preset = spec.partition(":")
    return route_id, preset or "default"


def find_route(route_id: str) -> route_lib.Route:
    for route in route_lib.discover_routes():
        if route.route_id == route_id:
            return route
    raise KeyError(f"fallback route {route_id!r} was not found")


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
    wait_for_socket(socket_path, proc, 8)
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


def parse_args(arguments: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", required=True)
    parser.add_argument("--binary", type=Path, default=Path.home() / ".local/bin/gruve-pager")
    parser.add_argument("--alacritty", default="alacritty")
    parser.add_argument("--fallback-route", default="dictation:paste")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args(arguments)


def main() -> int:
    ns = parse_args()
    if not ns.binary.exists():
        raise FileNotFoundError(f"{ns.binary} does not exist; build it with: go build -o {ns.binary} ./converse/pager")

    agent, folder = chosen_agent()
    state_dir = listener_home() / "pager"
    state_dir.mkdir(parents=True, exist_ok=True)

    fallback_proc: subprocess.Popen[str] | None = None
    fallback_socket = state_dir / "fallback.sock"
    try:
        try:
            fallback_socket.unlink()
        except FileNotFoundError:
            pass
        fallback_proc = start_fallback(ns.fallback_route, fallback_socket) if ns.fallback_route else None

        helper_cmd = [
            str(ns.binary),
            "--socket",
            str(Path(ns.socket)),
            "--control-socket",
            str(state_dir / "control.sock"),
            "--fallback-socket",
            str(fallback_socket if fallback_proc else ""),
            "--agent-argv-json",
            json.dumps(agent),
            "--agent-cwd",
            folder,
            "--alacritty",
            ns.alacritty,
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
    except (OSError, RuntimeError, ValueError, KeyError) as exc:
        raise SystemExit(f"agent pager: {exc}")
