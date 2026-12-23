#!/usr/bin/env python3
"""Send eva-ears transcript segments into a persistent Grok ACP session."""

from __future__ import annotations

import argparse
import json
import queue
import shlex
import socket
import subprocess
import sys
import threading
from pathlib import Path
from typing import Any

from eva_paths import default_socket


DEFAULT_SOCKET = default_socket()
DEFAULT_ARGV = [
    "grok",
    "agent",
    "--no-leader",
    "--always-approve",
    "--agent-profile",
    str(Path.home() / ".grok/agents/composer-relaxed.md"),
    "--model",
    "grok-composer-2.5-fast",
    "stdio",
]


class AcpClient:
    def __init__(self, argv: list[str], cwd: str, *, echo: bool = True) -> None:
        self.proc = subprocess.Popen(
            argv,
            cwd=cwd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=sys.stderr,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
        )
        if self.proc.stdin is None or self.proc.stdout is None:
            raise RuntimeError("failed to open ACP stdio pipes")
        self.stdin = self.proc.stdin
        self.stdout = self.proc.stdout
        self.echo = echo
        self.next_id = 1
        self.pending: dict[int, queue.Queue[dict[str, Any]]] = {}
        self.pending_lock = threading.Lock()
        self.agent_chunks: queue.Queue[str | None] = queue.Queue()
        self.reader = threading.Thread(target=self._read_loop, daemon=True)
        self.reader.start()

    def _write(self, msg: dict[str, Any]) -> None:
        self.stdin.write(json.dumps(msg, ensure_ascii=False) + "\n")
        self.stdin.flush()

    def call(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        with self.pending_lock:
            msg_id = self.next_id
            self.next_id += 1
            q: queue.Queue[dict[str, Any]] = queue.Queue(maxsize=1)
            self.pending[msg_id] = q
        self._write({"jsonrpc": "2.0", "id": msg_id, "method": method, "params": params})
        resp = q.get()
        if "error" in resp and resp["error"]:
            err = resp["error"]
            raise RuntimeError(f"{method}: {err.get('message', err)}")
        result = resp.get("result")
        return result if isinstance(result, dict) else {}

    def _read_loop(self) -> None:
        for line in self.stdout:
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if "id" in msg and "method" in msg:
                self._write(
                    {
                        "jsonrpc": "2.0",
                        "id": msg["id"],
                        "error": {"code": -32601, "message": "method not found"},
                    }
                )
                continue
            if "id" in msg:
                try:
                    msg_id = int(msg["id"])
                except (TypeError, ValueError):
                    continue
                with self.pending_lock:
                    q = self.pending.pop(msg_id, None)
                if q:
                    q.put(msg)
                continue
            if msg.get("method") == "session/update":
                self._handle_update(msg.get("params") or {})
        self.agent_chunks.put(None)

    def _handle_update(self, params: dict[str, Any]) -> None:
        update = params.get("update")
        if not isinstance(update, dict):
            return
        if update.get("sessionUpdate") != "agent_message_chunk":
            return
        content = update.get("content")
        text = ""
        if isinstance(content, dict):
            text = str(content.get("text") or "")
        if text:
            self.agent_chunks.put(text)

    def initialize(self) -> str:
        result = self.call(
            "initialize",
            {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": False, "writeTextFile": False},
                    "terminal": False,
                },
                "clientInfo": {"name": "eva-ears", "title": "eva-ears", "version": "1"},
            },
        )
        meta = result.get("_meta") if isinstance(result.get("_meta"), dict) else {}
        model_state = meta.get("modelState") if isinstance(meta.get("modelState"), dict) else {}
        return str(model_state.get("currentModelId") or "")

    def new_session(self, cwd: str) -> str:
        result = self.call("session/new", {"cwd": cwd, "mcpServers": []})
        session = result.get("sessionId") or result.get("id")
        if not session:
            raise RuntimeError("session/new returned no session id")
        return str(session)

    def prompt(self, session_id: str, text: str) -> str:
        while not self.agent_chunks.empty():
            try:
                self.agent_chunks.get_nowait()
            except queue.Empty:
                break

        done: queue.Queue[dict[str, Any] | BaseException] = queue.Queue(maxsize=1)

        def run_prompt() -> None:
            try:
                done.put(
                    self.call(
                        "session/prompt",
                        {
                            "sessionId": session_id,
                            "prompt": [{"type": "text", "text": text}],
                        },
                    )
                )
            except BaseException as exc:
                done.put(exc)

        threading.Thread(target=run_prompt, daemon=True).start()
        chunks: list[str] = []
        while True:
            try:
                result = done.get_nowait()
            except queue.Empty:
                try:
                    chunk = self.agent_chunks.get(timeout=0.05)
                except queue.Empty:
                    continue
                if chunk is None:
                    raise RuntimeError("ACP agent exited")
                if self.echo:
                    print(chunk, end="", flush=True)
                chunks.append(chunk)
                continue
            if isinstance(result, BaseException):
                raise result
            if self.echo:
                print("", flush=True)
            return "".join(chunks).strip()

    def close(self) -> None:
        try:
            self.stdin.close()
        except OSError:
            pass
        if self.proc.poll() is None:
            self.proc.terminate()


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        print(f"socket_grok_acp.py: ignoring non-JSON line: {line[:80]!r}", file=sys.stderr)
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


def serve(ns: argparse.Namespace) -> None:
    argv = shlex.split(ns.argv) if ns.argv else DEFAULT_ARGV
    client = AcpClient(argv, ns.cwd)
    try:
        model = client.initialize()
        session_id = client.new_session(ns.cwd)
        print(f"socket_grok_acp.py: ready model={model or '?'} session={session_id}", file=sys.stderr)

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
                    prompt = f"{ns.prompt_prefix}{text}{ns.prompt_suffix}"
                    try:
                        client.prompt(session_id, prompt)
                    except Exception as exc:
                        print(f"socket_grok_acp.py: {exc}", file=sys.stderr, flush=True)
        try:
            sock_path.unlink()
        except FileNotFoundError:
            pass
    finally:
        client.close()


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--socket", default=DEFAULT_SOCKET)
    parser.add_argument("--cwd", default=str(Path.home()))
    parser.add_argument("--argv", help="ACP argv as one shell-quoted string")
    parser.add_argument("--prompt-prefix", default="")
    parser.add_argument("--prompt-suffix", default="")
    return parser.parse_args()


def main() -> int:
    serve(parse_args())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
