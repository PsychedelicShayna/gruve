"""Paste or type each phrase from the listener into the focused X11 window, and press the key that
a phrase may end with ("... enter")."""

from __future__ import annotations

import argparse
import shutil
import subprocess
from typing import Callable

from ..core.paths import listener_socket
from ..hear.phrases import receive, split_key


def run(*argv: str, input_text: str | None = None) -> None:
    subprocess.run(argv, input=input_text, text=True, check=True)


CLIPBOARDS = (
    ("xclip", "-selection", "clipboard"),
    ("xsel", "--clipboard", "--input"),
    ("wl-copy",),
)


def copy_clipboard(text: str) -> None:
    """Each of these programs stays, to hand the text over whenever an application asks for it.

    It gets a session of its own, so that it also stays when whoever pasted is ended, and an
    application that is slow to ask still gets the last paste.
    """
    for argv in CLIPBOARDS:
        if shutil.which(argv[0]):
            subprocess.run(argv, input=text, text=True, check=True, start_new_session=True)
            return
    raise RuntimeError("no clipboard helper found; install xclip, xsel, or wl-copy")


def shift_v(text: str) -> None:
    copy_clipboard(text)
    run("xdotool", "key", "--clearmodifiers", "shift+v")


def ctrl_shift_v(text: str) -> None:
    copy_clipboard(text)
    run("xdotool", "key", "--clearmodifiers", "ctrl+shift+v")


def type_with_xdotool(text: str) -> None:
    run("xdotool", "type", "--clearmodifiers", "--delay", "0", text)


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


def handle_text(
    text: str,
    actions: list[Callable[[str], None]],
    recognize_key: bool,
    trailing_key_mode: str = "keep-prefix",
) -> None:
    key: str | None = None
    if recognize_key:
        text, key = split_key(text)
        if key and trailing_key_mode == "command-only":
            text = ""
    if text:
        for action in actions:
            action(text)
    if key:
        keypress(key)


def parse_args(arguments: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--socket", default=listener_socket())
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
    return parser.parse_args(arguments)


def main() -> int:
    ns = parse_args()
    names = ns.action or ["ctrl-shift-v"]
    actions = [ACTION_MAP[name] for name in names]
    for text in receive(ns.socket, ns.forever):
        handle_text(text, actions, ns.recognize_trailing_key, ns.trailing_key_mode)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
