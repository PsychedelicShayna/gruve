#!/usr/bin/env python3
"""Pick the active eva-ears route.

Routes live under:
  ~/.local/share/eva-ears/routes/<route>/route.toml

Selection is stored as:
  routes/active.toml   -> selected route.toml
  routes/active-preset -> selected preset name
"""

from __future__ import annotations

import argparse
import curses
import os
import subprocess
import sys
from pathlib import Path

import route_lib


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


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


def daemon_running() -> bool:
    pid = read_pid(route_lib.data_dir() / "eva-ears.pid")
    return pid_alive(pid)


def restart_if_running() -> None:
    if not daemon_running():
        return
    subprocess.run([str(route_lib.data_dir() / "i3eva.py"), "--restart"], check=False)


def current_choice_text() -> str:
    try:
        route, preset = route_lib.read_active_route()
        return f"{route.route_id}:{preset}"
    except Exception:
        return "(none)"


def find_choice(spec: str, choices: list[route_lib.RouteChoice]) -> route_lib.RouteChoice:
    route_id, _, preset = spec.partition(":")
    for choice in choices:
        if choice.route.route_id != route_id:
            continue
        if not preset or choice.preset == preset:
            return choice
    available = ", ".join(f"{c.route.route_id}:{c.preset}" for c in choices)
    raise KeyError(f"no route preset {spec!r}; available: {available}")


def apply_choice(choice: route_lib.RouteChoice, *, restart: bool) -> None:
    route_lib.set_active_route(choice.route, choice.preset)
    print(f"active route: {choice.route.route_id}:{choice.preset}")
    if restart:
        restart_if_running()


def group_starts(choices: list[route_lib.RouteChoice]) -> list[int]:
    starts: list[int] = []
    last = object()
    for idx, choice in enumerate(choices):
        if choice.route.group != last:
            starts.append(idx)
            last = choice.route.group
    return starts


def next_group(index: int, choices: list[route_lib.RouteChoice]) -> int:
    for start in group_starts(choices):
        if start > index:
            return start
    return 0


def prev_group(index: int, choices: list[route_lib.RouteChoice]) -> int:
    starts = group_starts(choices)
    previous = starts[-1] if starts else 0
    for start in starts:
        if start >= index:
            return previous
        previous = start
    return previous


def draw(stdscr: curses.window, choices: list[route_lib.RouteChoice], index: int) -> None:
    stdscr.erase()
    height, width = stdscr.getmaxyx()
    title = "evaroute - j/k or arrows move, h/l or shift-tab/tab jump groups, enter selects, q exits"
    stdscr.addnstr(0, 0, title, width - 1, curses.A_BOLD)
    stdscr.addnstr(1, 0, f"current: {current_choice_text()}", width - 1)
    row = 3
    last_group = ""
    for idx, choice in enumerate(choices):
        if row >= height - 1:
            break
        if choice.route.group != last_group:
            last_group = choice.route.group
            stdscr.addnstr(row, 0, last_group, width - 1, curses.A_UNDERLINE)
            row += 1
            if row >= height - 1:
                break
        marker = ">" if idx == index else " "
        label = f"{marker} {choice.route.name} / {choice.label}"
        attr = curses.A_REVERSE if idx == index else curses.A_NORMAL
        stdscr.addnstr(row, 0, label, width - 1, attr)
        row += 1
        if choice.description and row < height - 1:
            desc = f"    {choice.description}"
            stdscr.addnstr(row, 0, desc, width - 1, curses.A_DIM)
            row += 1
    stdscr.refresh()


def picker(stdscr: curses.window, choices: list[route_lib.RouteChoice]) -> route_lib.RouteChoice | None:
    curses.curs_set(0)
    stdscr.keypad(True)
    index = 0
    try:
        active_route, active_preset = route_lib.read_active_route()
        for idx, choice in enumerate(choices):
            if choice.route.route_id == active_route.route_id and choice.preset == active_preset:
                index = idx
                break
    except Exception:
        pass
    while True:
        draw(stdscr, choices, index)
        key = stdscr.getch()
        if key in (ord("q"), 27):
            return None
        if key in (ord("j"), curses.KEY_DOWN):
            index = (index + 1) % len(choices)
        elif key in (ord("k"), curses.KEY_UP):
            index = (index - 1) % len(choices)
        elif key in (ord("l"), curses.KEY_RIGHT, 9):
            index = next_group(index, choices)
        elif key in (ord("h"), curses.KEY_LEFT, curses.KEY_BTAB):
            index = prev_group(index, choices)
        elif key in (10, 13, curses.KEY_ENTER):
            return choices[index]


def list_routes(choices: list[route_lib.RouteChoice]) -> None:
    current = current_choice_text()
    print(f"current: {current}")
    for choice in choices:
        tag = "*" if f"{choice.route.route_id}:{choice.preset}" == current else " "
        print(f"{tag} {choice.route.route_id}:{choice.preset}")
        print(f"    {choice.route.group} / {choice.route.name} / {choice.label}")
        if choice.description:
            print(f"    {choice.description}")


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Pick the active eva-ears route.",
        epilog=(
            "Examples:\n"
            "  evaroute\n"
            "  evaroute --list\n"
            "  evaroute --set dictation:paste\n"
            "  evaroute --set terminal-grok-acp:composer-to-grok --no-restart"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--set", metavar="ROUTE[:PRESET]")
    parser.add_argument("--no-restart", action="store_true")
    return parser.parse_args()


def main() -> int:
    route_lib.ensure_active_route()
    choices = route_lib.route_choices()
    if not choices:
        raise RuntimeError(f"no routes found in {route_lib.routes_dir()}")
    ns = parse_args()
    if ns.list:
        list_routes(choices)
        return 0
    restart = not ns.no_restart
    if ns.set:
        apply_choice(find_choice(ns.set, choices), restart=restart)
        return 0
    choice = curses.wrapper(picker, choices)
    if choice is None:
        return 0
    apply_choice(choice, restart=restart)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        eprint("evaroute: command failed")
        eprint("")
        eprint("what failed:")
        eprint(f"  {exc}")
        eprint("")
        eprint("what you can try:")
        eprint("  evaroute --list")
        eprint("  evaroute --set dictation:paste")
        raise SystemExit(1)
