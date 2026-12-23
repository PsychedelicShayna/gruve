#!/usr/bin/env python3
"""Rewrite eva-ears segments through xAI, then paste/type the rewritten result."""

from __future__ import annotations

import argparse
import json
import socket
import sys
import uuid
from pathlib import Path

from eva_paths import default_socket
from socket_desktop import ACTION_MAP, handle_text
from socket_xai_rewrite import DEFAULT_API, DEFAULT_MODEL, PROMPTS, resolve_instructions, rewrite_text


DEFAULT_SOCKET = default_socket()


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        print(f"socket_xai_to_desktop.py: ignoring non-JSON line: {line[:80]!r}", file=sys.stderr)
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


def serve(ns: argparse.Namespace, instructions: str) -> None:
    action_names = ns.action or ["ctrl-shift-v"]
    actions = [ACTION_MAP[name] for name in action_names]
    sock_path = Path(ns.socket)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(ns.socket)
        server.listen(1)
        conn, _ = server.accept()
        with conn, conn.makefile("r", encoding="utf-8", errors="replace") as lines:
            for line in lines:
                text = segment_text(line)
                if not text:
                    continue
                try:
                    rewritten = rewrite_text(
                        text,
                        api=ns.api,
                        proxy=ns.proxy,
                        model=ns.model,
                        instructions=instructions,
                        prompt_cache_key=ns.prompt_cache_key,
                        timeout=ns.timeout,
                    )
                    if rewritten:
                        handle_text(rewritten, actions, ns.recognize_trailing_key)
                except Exception as exc:
                    print(f"socket_xai_to_desktop.py: {exc}", file=sys.stderr, flush=True)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--socket", default=DEFAULT_SOCKET)
    parser.add_argument("--api", choices=("responses", "completions"), default=DEFAULT_API)
    parser.add_argument("--proxy", action="store_true")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--style", choices=sorted(PROMPTS), default="rp")
    parser.add_argument("--instructions")
    parser.add_argument("--instructions-file")
    parser.add_argument("--prompt-cache-key", default="")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--action", choices=sorted(ACTION_MAP), action="append", default=[])
    parser.add_argument("--recognize-trailing-key", action="store_true")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    if not ns.prompt_cache_key:
        ns.prompt_cache_key = str(uuid.uuid4())
    serve(ns, resolve_instructions(ns))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        print("socket_xai_to_desktop.py: command failed", file=sys.stderr)
        print("", file=sys.stderr)
        print("what failed:", file=sys.stderr)
        print(f"  {exc}", file=sys.stderr)
        print("", file=sys.stderr)
        print("what you can try:", file=sys.stderr)
        print("  socket_xai_to_desktop.py --help", file=sys.stderr)
        print("  socket_xai_to_desktop.py --proxy --api completions --style rp --action ctrl-shift-v", file=sys.stderr)
        print(
            "  socket_xai_to_desktop.py --proxy --api responses --model grok-4.3 --style rp --action ctrl-shift-v",
            file=sys.stderr,
        )
        raise SystemExit(1)
