"""A session with an agent program that speaks the Agent Client Protocol over stdin and stdout."""
from __future__ import annotations

import json
import os
import queue
import select
import subprocess
import sys
import threading
import tomllib
from pathlib import Path
from typing import Any

from ..core.paths import listener_home


def chosen_agent() -> tuple[list[str], str]:
    """The command of the agent that gets what is said, and the folder it works in.

    There is no default: an agent acts on what it hears, so a person has to choose it.
    """
    path = listener_home() / "agent.toml"
    try:
        settings = tomllib.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise RuntimeError(f'no agent is chosen; write its command to {path}, such as argv = ["opencode", "acp"]') from None
    argv = settings.get("argv")
    if not isinstance(argv, list) or not argv or not all(isinstance(item, str) for item in argv):
        raise ValueError(f'{path} needs argv = ["program", "argument"]')
    return argv, str(Path(settings.get("cwd", "~")).expanduser())


# How long output may still arrive after the agent has ended. A program it left behind can hold the pipe open for ever.
DRAIN_TIME = 2


class Agent:
    def __init__(self, argv: list[str], cwd: str) -> None:
        self.proc = subprocess.Popen(
            argv,
            cwd=cwd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            encoding="utf-8",
            errors="replace",
        )
        if self.proc.stdin is None or self.proc.stdout is None:
            raise RuntimeError("could not talk to the agent")
        self.stdin = self.proc.stdin
        self.stdout = self.proc.stdout
        os.set_blocking(self.stdin.fileno(), False)
        self.write_lock = threading.Lock()
        self.next_id = 1
        self.pending: dict[int, queue.Queue[dict[str, Any]]] = {}
        self.pending_lock = threading.Lock()
        self.ended = False
        self.agent_chunks: queue.Queue[str | None] = queue.Queue()
        self.reader = threading.Thread(target=self._read_loop, daemon=True)
        self.reader.start()
        threading.Thread(target=self._watch, daemon=True).start()

    def _write(self, msg: dict[str, Any]) -> None:
        """Wait until it has room, but not once it has ended: a program it left behind can keep a full pipe open."""
        rest = (json.dumps(msg, ensure_ascii=False) + "\n").encode()
        with self.write_lock:
            while rest:
                if self.ended:
                    raise BrokenPipeError("the agent has ended")
                if select.select([], [self.stdin], [], 0.2)[1]:
                    rest = rest[os.write(self.stdin.fileno(), rest):]

    def call(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        with self.pending_lock:
            if self.ended:
                raise RuntimeError("the agent has ended")
            msg_id = self.next_id
            self.next_id += 1
            q: queue.Queue[dict[str, Any]] = queue.Queue(maxsize=1)
            self.pending[msg_id] = q
        try:
            self._write({"jsonrpc": "2.0", "id": msg_id, "method": method, "params": params})
        except OSError:
            with self.pending_lock:
                self.pending.pop(msg_id, None)
            raise RuntimeError("the agent has ended") from None
        resp = q.get()
        if "error" in resp and resp["error"]:
            err = resp["error"]
            raise RuntimeError(f"{method}: {err.get('message', err)}")
        result = resp.get("result")
        return result if isinstance(result, dict) else {}

    def _read_loop(self) -> None:
        try:
            self._read_messages()
        except OSError:
            pass  # It no longer reads what we answer.
        finally:
            self._end()

    def _watch(self) -> None:
        self.proc.wait()
        self.reader.join(DRAIN_TIME)
        self._end()

    def _end(self) -> None:
        with self.pending_lock:
            self.ended = True
            waiting, self.pending = self.pending, {}
        for q in waiting.values():
            q.put({"error": {"message": "the agent has ended"}})
        self.agent_chunks.put(None)

    def _read_messages(self) -> None:
        for line in self.stdout:
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            if "id" in msg and "method" in msg:
                print(f"refused {msg['method']}, which the agent asked for: GRUVE cannot answer it yet", file=sys.stderr, flush=True)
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
                "clientInfo": {"name": "gruve", "title": "GRUVE", "version": "1"},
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

    def prompt(self, session_id: str, text: str) -> None:
        """Send it, and print the answer until the agent is done."""
        while not self.agent_chunks.empty():
            self.agent_chunks.get_nowait()
        done: queue.Queue[BaseException | None] = queue.Queue(maxsize=1)

        def run_prompt() -> None:
            try:
                self.call("session/prompt", {"sessionId": session_id, "prompt": [{"type": "text", "text": text}]})
                done.put(None)
            except BaseException as exc:
                done.put(exc)

        threading.Thread(target=run_prompt, daemon=True).start()
        # All of the answer is queued before the agent says that it is done.
        while not (done.full() and self.agent_chunks.empty()):
            try:
                chunk = self.agent_chunks.get(timeout=0.05)
            except queue.Empty:
                continue
            if chunk is None:
                raise RuntimeError("the agent has ended")
            print(chunk, end="", flush=True)
        if failure := done.get():
            raise failure
        print(flush=True)

    def close(self) -> None:
        try:
            self.stdin.close()
        except OSError:
            pass
        self.proc.terminate()
        try:
            self.proc.wait(5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
