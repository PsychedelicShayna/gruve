#!/usr/bin/env python3
"""Receive eva-ears JSONL segments over a Unix socket and write them to X11 apps.

The four intended swap/combine points are:

- shift_v(text)
- ctrl_shift_v(text)
- type_with_xdotool(text)
- trailing_word_recognizer(text)
"""

from __future__ import annotations

import argparse
import json
import re
import socket
import subprocess
import sys
from pathlib import Path
from typing import Callable

from eva_paths import default_socket


DEFAULT_SOCKET = default_socket()

TRAILING_KEYS: tuple[tuple[str, str], ...] = (
    ("carriage return", "Return"),
    ("press enter", "Return"),
    ("hit enter", "Return"),
    ("submit", "Return"),
    ("send", "Return"),
    ("enter", "Return"),
    ("return", "Return"),
    ("escape", "Escape"),
    ("esc", "Escape"),
    ("tab", "Tab"),
    ("backspace", "BackSpace"),
    ("delete", "Delete"),
)


def run(*argv: str, input_text: str | None = None) -> None:
    subprocess.run(argv, input=input_text, text=True, check=True)


def copy_clipboard(text: str) -> None:
    if command_exists("xclip"):
        run("xclip", "-selection", "clipboard", input_text=text)
        return
    if command_exists("xsel"):
        run("xsel", "--clipboard", "--input", input_text=text)
        return
    if command_exists("wl-copy"):
        run("wl-copy", input_text=text)
        return
    raise RuntimeError("no clipboard helper found; install xclip, xsel, or wl-copy")


def command_exists(name: str) -> bool:
    return subprocess.run(
        ["bash", "-lc", f"command -v {name} >/dev/null 2>&1"],
        check=False,
    ).returncode == 0


def shift_v(text: str) -> None:
    copy_clipboard(text)
    run("xdotool", "key", "--clearmodifiers", "shift+v")


def ctrl_shift_v(text: str) -> None:
    copy_clipboard(text)
    run("xdotool", "key", "--clearmodifiers", "ctrl+shift+v")


def type_with_xdotool(text: str) -> None:
    run("xdotool", "type", "--clearmodifiers", "--delay", "0", text)


def trailing_word_recognizer(text: str, mode: str = "keep-prefix") -> tuple[str, str | None]:
    """Return (text_without_command, xdotool_key_or_none)."""
    stripped = text.strip()
    comparable = re.sub(r"[^\w\s-]", "", stripped.lower()).strip()
    for phrase, key in TRAILING_KEYS:
        if comparable == phrase:
            return "", key
        if comparable.endswith(" " + phrase):
            if mode == "command-only":
                return "", key
            keep_words = len(comparable[: -len(phrase)].rstrip().split())
            original_words = stripped.split()
            return " ".join(original_words[:keep_words]).strip(), key
    return text, None


def keypress(key: str) -> None:
    run("xdotool", "key", "--clearmodifiers", key)


def print_text(text: str) -> None:
    print(text, flush=True)


ACTION_MAP: dict[str, Callable[[str], None]] = {
    "shift-v": shift_v,
    "ctrl-shift-v": ctrl_shift_v,
    "type": type_with_xdotool,
    "print": print_text,
}


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        print(f"socket_desktop.py: ignoring non-JSON line: {line[:80]!r}", file=sys.stderr)
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


def handle_text(
    text: str,
    actions: list[Callable[[str], None]],
    recognize_key: bool,
    trailing_key_mode: str = "keep-prefix",
) -> None:
    key: str | None = None
    if recognize_key:
        text, key = trailing_word_recognizer(text, trailing_key_mode)
    if text:
        for action in actions:
            action(text)
    if key:
        keypress(key)


def serve(
    path: str,
    actions: list[Callable[[str], None]],
    recognize_key: bool,
    forever: bool,
    trailing_key_mode: str = "keep-prefix",
) -> None:
    sock_path = Path(path)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass

    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(path)
        server.listen(1)
        while True:
            conn, _ = server.accept()
            with conn, conn.makefile("r", encoding="utf-8", errors="replace") as lines:
                for line in lines:
                    text = segment_text(line)
                    if text:
                        handle_text(text, actions, recognize_key, trailing_key_mode)
            if not forever:
                break

    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--socket", default=DEFAULT_SOCKET)
    parser.add_argument(
        "--action",
        choices=sorted(ACTION_MAP),
        action="append",
        default=[],
        help="output action; may be repeated; default ctrl-shift-v",
    )
    parser.add_argument("--recognize-trailing-key", action="store_true")
    parser.add_argument(
        "--trailing-key-mode",
        choices=("keep-prefix", "command-only"),
        default="keep-prefix",
        help="keep-prefix keeps text before a trailing key word; command-only drops the whole segment",
    )
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    names = ns.action or ["ctrl-shift-v"]
    actions = [ACTION_MAP[name] for name in names]
    serve(ns.socket, actions, ns.recognize_trailing_key, ns.forever, ns.trailing_key_mode)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
