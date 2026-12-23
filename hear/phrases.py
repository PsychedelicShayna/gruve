"""Receive the listener's phrases on a Unix socket, and find the key named at the end of one."""
import json
import re
import socket
import sys
from pathlib import Path

# Words at the end of a phrase that stand for a key, by the name the key has in X11.
KEYS = {
    "carriage return": "Return",
    "press enter": "Return",
    "hit enter": "Return",
    "submit": "Return",
    "send": "Return",
    "enter": "Return",
    "return": "Return",
    "escape": "Escape",
    "esc": "Escape",
    "tab": "Tab",
    "backspace": "BackSpace",
    "delete": "Delete",
}


def split_key(text):
    """A phrase without the key named at its end, and that key: "Ship it. Press enter." is "Ship it.", "Return"."""
    words = re.sub(r"[^\w\s-]", "", text.lower()).strip()
    for name, key in KEYS.items():
        if words == name or words.endswith(" " + name):
            keep = len(words.removesuffix(name).split())
            return " ".join(text.split()[:keep]), key
    return text, None


def phrase(line):
    """The text of one line from the listener, or None if there is none to handle."""
    try:
        segment = json.loads(line)
    except json.JSONDecodeError:
        print(f"ignoring a line that is not JSON: {line[:80]!r}", file=sys.stderr, flush=True)
        return None
    if segment.get("label", "speech") != "speech":
        return None
    return str(segment.get("text") or "").strip() or None


def receive(path, forever=False):
    """Every phrase as it arrives. With `forever`, one connection after another is served.

    `gruve listen` needs `forever`: it connects once by itself to see whether the receiver is
    ready, and again at the end to see whether it is done.
    """
    path = Path(path)
    path.unlink(missing_ok=True)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(str(path))
        server.listen(1)
        while True:
            connection, _ = server.accept()
            with connection, connection.makefile("r", encoding="utf-8", errors="replace") as lines:
                for line in lines:
                    if text := phrase(line):
                        yield text
            if not forever:
                break
    path.unlink(missing_ok=True)
