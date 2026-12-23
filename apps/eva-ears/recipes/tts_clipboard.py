#!/usr/bin/env python3
"""bnuuy-tts clipboard TTS helper.

This follows the same path as the Control+Menu binding and the
tts-clipboard skill:

1. make sure bnuuy-tts is up,
2. write text to all X11 selections with ~/.grok/bin/xclip-all.sh,
3. call bnuuy-tts toggle-primary.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path


BNUUY = Path.home() / ".local/bin/bnuuy-tts"
XCLIP_ALL = Path.home() / ".grok/bin/xclip-all.sh"


def run(argv: list[str], *, input_text: str | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        argv,
        input=input_text,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=check,
    )


def ensure_daemon() -> None:
    active = run(["systemctl", "--user", "is-active", "bnuuy-tts.service"], check=False)
    if active.returncode != 0 or active.stdout.strip() != "active":
        restart = run(["systemctl", "--user", "restart", "bnuuy-tts.service"], check=False)
        if restart.returncode != 0:
            raise RuntimeError((restart.stderr or restart.stdout or "failed to restart bnuuy-tts.service").strip())

    status = run([str(BNUUY), "status"], check=False)
    sockets = run([str(BNUUY), "sockets"], check=False)
    voices = run([str(BNUUY), "voices"], check=False)
    if status.returncode != 0:
        raise RuntimeError((status.stderr or status.stdout or "bnuuy-tts status failed").strip())
    combined = "\n".join([status.stdout, sockets.stdout, voices.stdout])
    if "sarah" not in combined:
        raise RuntimeError("bnuuy-tts is running, but the sarah voice was not reported")


def speak(text: str, *, preflight: bool = True) -> None:
    text = text.strip()
    if not text:
        return
    if not XCLIP_ALL.exists():
        raise RuntimeError(f"xclip helper not found: {XCLIP_ALL}")
    if shutil.which("xclip") is None:
        raise RuntimeError("xclip not found in PATH; clipboard TTS cannot update selections")
    if preflight:
        ensure_daemon()
    clip = run([str(XCLIP_ALL)], input_text=text, check=False)
    if clip.returncode != 0:
        raise RuntimeError((clip.stderr or clip.stdout or "xclip-all.sh failed").strip())
    subprocess.Popen(
        [str(BNUUY), "toggle-primary"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        start_new_session=True,
    )


def main() -> int:
    text = sys.stdin.read()
    if len(sys.argv) > 1:
        text += " ".join(sys.argv[1:])
    speak(text)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
