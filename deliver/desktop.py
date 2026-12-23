"""Paste or type each phrase from the listener into the focused X11 window, and press the key that
a phrase may end with ("... enter")."""

from __future__ import annotations

import argparse
import re
import subprocess
from typing import Callable

from ..core.paths import listener_socket
from ..hear.phrases import receive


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
