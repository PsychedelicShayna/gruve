"""Choose the route that handles the listener's phrases."""

from __future__ import annotations

import argparse
import curses

from . import routes as route_lib, session


def restart_if_running() -> None:
    config = session.load_config()
    with session.changing(config):  # One that is being started may have read the old choice.
        running = session.running(config)[0] and "stop_pressed" not in session.read_state(config)
    if running:
        session.restart(config)


def current_choice_text() -> str:
    try:
        route, preset = route_lib.read_active_route()
        return f"{route.route_id}:{preset}"
    except Exception:
        return "(none)"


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
    title = "listener route - j/k or arrows move, h/l or shift-tab/tab jump groups, enter selects, q exits"
    stdscr.addnstr(0, 0, title, width - 1, curses.A_BOLD)
    stdscr.addnstr(1, 0, f"current: {current_choice_text()}", width - 1)
    lines: list[tuple[str, int]] = []
    chosen = 0
    last_group = ""
    for idx, choice in enumerate(choices):
        if choice.route.group != last_group:
            last_group = choice.route.group
            lines.append((last_group, curses.A_UNDERLINE))
        if idx == index:
            chosen = len(lines)
        marker = ">" if idx == index else " "
        lines.append((f"{marker} {choice.route.name} / {choice.label}", curses.A_REVERSE if idx == index else curses.A_NORMAL))
        if choice.description:
            lines.append((f"    {choice.description}", curses.A_DIM))
    room = max(0, height - 4)
    top = max(0, min(chosen - room // 2, len(lines) - room))  # The choice stays near the middle of a long list.
    for row, (text, attr) in enumerate(lines[top : top + room], 3):
        stdscr.addnstr(row, 0, text, width - 1, attr)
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


def parse_args(arguments: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        prog="gruve listen route",
        description="Choose the route that handles the listener's phrases.",
        epilog=(
            "Examples:\n"
            "  gruve listen route\n"
            "  gruve listen route --list\n"
            "  gruve listen route --set dictation:paste --no-restart"
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--set", metavar="ROUTE[:PRESET]")
    parser.add_argument("--no-restart", action="store_true")
    return parser.parse_args(arguments)


def main(arguments: list[str]) -> int:
    ns = parse_args(arguments)
    route_lib.ensure_active_route()
    choices = route_lib.route_choices()
    if not choices:
        raise RuntimeError(f"no routes found in {route_lib.routes_dir()}")
    if ns.list:
        list_routes(choices)
        return 0
    restart = not ns.no_restart
    if ns.set:
        apply_choice(route_lib.find_choice(ns.set, choices), restart=restart)
        return 0
    choice = curses.wrapper(picker, choices)
    if choice is None:
        return 0
    apply_choice(choice, restart=restart)
    return 0
