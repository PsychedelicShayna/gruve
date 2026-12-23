#!/usr/bin/env python3
"""Spoken Grok chat route: socket transcript -> Grok responses -> bnuuy TTS."""

from __future__ import annotations

import argparse
import json
import re
import socket
import sys
import uuid
from pathlib import Path
from typing import Any

import requests


SUPPORT = Path(__file__).resolve().parents[2] / "recipes"
sys.path.insert(0, str(SUPPORT))

from eva_paths import default_socket  # noqa: E402
from socket_xai_rewrite import (  # noqa: E402
    bearer,
    completion_url,
    extract_response_text,
    headers,
    rewrite_text,
)
from tts_clipboard import speak  # noqa: E402


SUBMIT_PHRASES: tuple[str, ...] = (
    "carriage return",
    "press enter",
    "hit enter",
    "submit",
    "send",
    "enter",
    "return",
)

DEFAULT_CHAT_INSTRUCTIONS = """\
You are Grok in a voice conversation with the user.
Respond naturally and conversationally.
Keep answers concise unless they ask for depth.
Do not mention transcription unless it is necessary to clarify what you heard.
"""

DEFAULT_INTENT_INSTRUCTIONS = """\
You are Eva's voice intent filter.

Input is live STT text that may contain disfluencies, partial corrections, or
spoken punctuation. Rewrite it into the message the user most likely intended
to send to Grok.

Preserve their meaning, tone, and technical terms. Do not answer the message.
Return only the rewritten user message. No commentary.
"""


def eprint(text: str) -> None:
    print(text, file=sys.stderr, flush=True)


def comparable_text(text: str) -> str:
    return re.sub(r"[^\w\s-]", "", text.lower()).strip()


def split_submit(text: str) -> tuple[str, bool]:
    stripped = text.strip()
    comparable = comparable_text(stripped)
    for phrase in SUBMIT_PHRASES:
        if comparable == phrase:
            return "", True
        if comparable.endswith(" " + phrase):
            keep_words = len(comparable[: -len(phrase)].rstrip().split())
            original_words = stripped.split()
            return " ".join(original_words[:keep_words]).strip(), True
    return stripped, False


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        eprint(f"grok-tts: ignoring non-JSON line: {line[:80]!r}")
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


def stream_response_text(resp: requests.Response) -> tuple[str, str]:
    resp.encoding = "utf-8"
    event_type = ""
    parts: list[str] = []
    output_items: list[Any] = []
    response_id = ""
    raw_response: dict[str, Any] | None = None

    for line in resp.iter_lines(decode_unicode=True):
        if not line or line.startswith(":"):
            continue
        if line.startswith("event: "):
            event_type = line[7:].strip()
            continue
        if not line.startswith("data: "):
            continue
        data = line[6:]
        if data == "[DONE]":
            break
        try:
            ev = json.loads(data)
        except json.JSONDecodeError:
            continue
        if not isinstance(ev, dict):
            continue
        typ = ev.get("type") or event_type
        if typ == "response.output_text.delta":
            delta = ev.get("delta")
            if isinstance(delta, str):
                parts.append(delta)
        elif typ in ("response.completed", "response.incomplete"):
            response = ev.get("response")
            if isinstance(response, dict):
                raw_response = response
                if response.get("id"):
                    response_id = str(response["id"])
                output_items = list(response.get("output") or [])
        elif typ in ("response.failed", "error"):
            raise RuntimeError(str(ev.get("message") or ev))

    text = "".join(parts).strip()
    if not text:
        text = extract_response_text(raw_response or {"output": output_items})
    return text.strip(), response_id


class GrokTtsRoute:
    def __init__(self, ns: argparse.Namespace) -> None:
        self.ns = ns
        self.prompt_cache_key = ns.prompt_cache_key or str(uuid.uuid4())
        self.previous_response_id = ""
        self.buffer: list[str] = []
        self.history: list[tuple[str, str]] = []

    def call_grok(self, user_text: str) -> str:
        token = bearer(self.ns.proxy)
        body: dict[str, Any] = {
            "model": self.ns.model,
            "stream": True,
            "store": True,
            "prompt_cache_key": self.prompt_cache_key,
        }
        if self.ns.chain == "server" and self.previous_response_id:
            body["input"] = [{"role": "user", "content": user_text}]
            body["previous_response_id"] = self.previous_response_id
        else:
            input_items: list[dict[str, Any]] = []
            if self.ns.chain == "client":
                for user, assistant in self.history:
                    input_items.append({"role": "user", "content": user})
                    input_items.append(
                        {
                            "role": "assistant",
                            "content": [{"type": "output_text", "text": assistant}],
                        }
                    )
            input_items.append({"role": "user", "content": user_text})
            body["input"] = input_items
            body["instructions"] = self.ns.instructions

        resp = requests.post(
            completion_url("responses", self.ns.proxy),
            headers=headers(
                token,
                proxy=self.ns.proxy,
                model=self.ns.model,
                prompt_cache_key=self.prompt_cache_key,
            ),
            json=body,
            stream=True,
            timeout=self.ns.timeout,
        )
        if not resp.ok:
            raise RuntimeError(resp.text[:1200])
        text, response_id = stream_response_text(resp)
        if response_id:
            self.previous_response_id = response_id
        return text

    def maybe_rewrite_intent(self, user_text: str) -> str:
        if not self.ns.intent_first:
            return user_text
        return rewrite_text(
            user_text,
            api=self.ns.intent_api,
            proxy=self.ns.proxy,
            model=self.ns.intent_model,
            instructions=self.ns.intent_instructions,
            prompt_cache_key=f"{self.prompt_cache_key}-intent",
            timeout=self.ns.timeout,
        ).strip()

    def submit(self, user_text: str) -> None:
        user_text = user_text.strip()
        if not user_text:
            return
        rewritten = self.maybe_rewrite_intent(user_text)
        eprint(f"grok-tts user> {rewritten}")
        response = self.call_grok(rewritten)
        if not response:
            eprint("grok-tts: empty response")
            return
        self.history.append((rewritten, response))
        print(response, flush=True)
        if not self.ns.no_tts:
            speak(response, preflight=not self.ns.skip_tts_preflight)

    def handle_segment(self, text: str) -> None:
        if self.ns.submit_mode == "immediate":
            self.submit(text)
            return

        prefix, should_submit = split_submit(text)
        if prefix:
            self.buffer.append(prefix)
            eprint(f"grok-tts buffered: {' '.join(self.buffer)}")
        if not should_submit:
            return

        user_text = " ".join(self.buffer).strip()
        self.buffer.clear()
        if user_text:
            self.submit(user_text)
        else:
            eprint("grok-tts: submit heard, but buffer was empty")


def serve(ns: argparse.Namespace, route: GrokTtsRoute) -> None:
    sock_path = Path(ns.socket)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
        server.bind(ns.socket)
        server.listen(1)
        while True:
            conn, _ = server.accept()
            with conn, conn.makefile("r", encoding="utf-8", errors="replace") as lines:
                for line in lines:
                    text = segment_text(line)
                    if text:
                        try:
                            route.handle_segment(text)
                        except Exception as exc:
                            eprint(f"grok-tts: {exc}")
            if not ns.forever:
                break
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Talk to Grok 4.3 responses over eva-ears and hear replies through bnuuy TTS.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--socket", default=default_socket())
    parser.add_argument("--model", default="grok-4.3")
    parser.add_argument("--proxy", action="store_true")
    parser.add_argument("--instructions", default=DEFAULT_CHAT_INSTRUCTIONS)
    parser.add_argument("--prompt-cache-key", default="")
    parser.add_argument("--chain", choices=("server", "client"), default="server")
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--submit-mode", choices=("keyword", "immediate"), default="keyword")
    parser.add_argument("--intent-first", action="store_true")
    parser.add_argument("--intent-api", choices=("completions", "responses"), default="completions")
    parser.add_argument("--intent-model", default="grok-composer-2.5-fast")
    parser.add_argument("--intent-instructions", default=DEFAULT_INTENT_INSTRUCTIONS)
    parser.add_argument("--no-tts", action="store_true")
    parser.add_argument("--skip-tts-preflight", action="store_true")
    parser.add_argument("--forever", action="store_true")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    route = GrokTtsRoute(ns)
    serve(ns, route)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        eprint("grok-tts: command failed")
        eprint("")
        eprint("what failed:")
        eprint(f"  {exc}")
        eprint("")
        eprint("what you can try:")
        eprint("  evaroute --set grok-tts:chat-submit")
        eprint("  evaroute --set grok-tts:intent-submit")
        eprint("  tail -f ~/.local/share/eva-ears/route.log")
        raise SystemExit(1)
