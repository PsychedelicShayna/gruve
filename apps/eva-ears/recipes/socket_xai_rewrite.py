#!/usr/bin/env python3
"""Receive eva-ears text and rewrite it through xAI chat/completions or responses.

This intentionally borrows only the tiny pieces needed from
the `delegate` tool: endpoint URLs, Grok proxy headers, and the
`~/.grok/auth.json` bearer-token fallback.
"""

from __future__ import annotations

import argparse
import json
import os
import socket
import sys
import uuid
from pathlib import Path
from typing import Any

import requests

from eva_paths import default_socket


DEFAULT_SOCKET = default_socket()
DEFAULT_API = "completions"
DEFAULT_MODEL = "grok-composer-2.5-fast"
COMPLETIONS_ONLY_MODELS = frozenset({"grok-composer-2.5-fast"})
GROK_AUTH = Path.home() / ".grok" / "auth.json"

API_RESPONSES_URL = "https://api.x.ai/v1/responses"
PROXY_RESPONSES_URL = "https://cli-chat-proxy.grok.com/v1/responses"
API_COMPLETIONS_URL = "https://api.x.ai/v1/chat/completions"
PROXY_COMPLETIONS_URL = "https://cli-chat-proxy.grok.com/v1/chat/completions"
CLIENT_VERSION = "0.2.3"

PROMPTS = {
    "rp": (
        "Rewrite the user's dictated text as concise roleplay prose. Preserve the "
        "meaning, keep it in first person when appropriate, and put physical "
        "actions or stage directions between asterisks. Return only the rewritten "
        "text, with no explanation or meta-commentary."
    ),
    "hajidere": (
        "Rewrite the user's dictated text in a shy hajidere voice with light, "
        "readable stutters. Preserve the meaning. Put actions or gestures between "
        "asterisks. Return only the rewritten text."
    ),
}


def bearer_from_grok_auth(path: Path = GROK_AUTH) -> str:
    data = json.loads(path.read_text(encoding="utf-8"))
    for entry in data.values():
        if isinstance(entry, dict):
            key = entry.get("key")
            if isinstance(key, str) and key.strip():
                return key.strip()
    raise RuntimeError(f"no bearer token in {path}")


def bearer(use_proxy: bool) -> str:
    for name in ("EVA_EARS_XAI_BEARER", "GROK_AUTH_TOKEN", "XAI_API_KEY", "GROK_API_KEY"):
        value = os.environ.get(name)
        if value:
            return value
    if use_proxy:
        return bearer_from_grok_auth()
    return bearer_from_grok_auth()


def headers(token: str, *, proxy: bool, model: str, prompt_cache_key: str) -> dict[str, str]:
    out = {
        "Authorization": f"Bearer {token}",
        "Accept": "text/event-stream",
        "x-grok-client-version": CLIENT_VERSION,
        "User-Agent": f"grok/{CLIENT_VERSION}",
    }
    if proxy:
        out["X-XAI-Token-Auth"] = "xai-grok-cli"
        out["x-grok-client-identifier"] = "delegate"
        out["x-grok-model-override"] = model
        if prompt_cache_key:
            out["x-grok-conv-id"] = prompt_cache_key
    return out


def completion_url(api: str, proxy: bool) -> str:
    if api == "responses":
        return PROXY_RESPONSES_URL if proxy else API_RESPONSES_URL
    return PROXY_COMPLETIONS_URL if proxy else API_COMPLETIONS_URL


def extract_response_text(data: dict[str, Any]) -> str:
    if isinstance(data.get("output_text"), str):
        return data["output_text"].strip()
    chunks: list[str] = []
    for item in data.get("output") or []:
        if not isinstance(item, dict):
            continue
        for block in item.get("content") or []:
            if not isinstance(block, dict):
                continue
            text = block.get("text")
            if isinstance(text, str):
                chunks.append(text)
    if chunks:
        return "".join(chunks).strip()
    choices = data.get("choices")
    if isinstance(choices, list) and choices:
        msg = choices[0].get("message") if isinstance(choices[0], dict) else {}
        if isinstance(msg, dict) and isinstance(msg.get("content"), str):
            return msg["content"].strip()
    return ""


def stream_responses_text(resp: requests.Response) -> str:
    resp.encoding = "utf-8"
    event_type = ""
    parts: list[str] = []
    output_items: list[Any] = []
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
                output_items = list(response.get("output") or [])
        elif typ in ("response.failed", "error"):
            raise RuntimeError(str(ev.get("message") or ev))
    if parts:
        return "".join(parts).strip()
    return extract_response_text({"output": output_items})


def stream_completions_text(resp: requests.Response) -> str:
    resp.encoding = "utf-8"
    parts: list[str] = []
    raw_response: dict[str, Any] | None = None
    for line in resp.iter_lines(decode_unicode=True):
        if not line or line.startswith(":"):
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
        if ev.get("error"):
            raise RuntimeError(str(ev["error"]))
        choices = ev.get("choices")
        if isinstance(choices, list) and choices:
            raw_response = {"choices": choices}
            first = choices[0] if isinstance(choices[0], dict) else {}
            delta = first.get("delta") if isinstance(first.get("delta"), dict) else {}
            content = delta.get("content")
            if isinstance(content, str):
                parts.append(content)
    if parts:
        return "".join(parts).strip()
    return extract_response_text(raw_response or {})


def rewrite_text(
    text: str,
    *,
    api: str,
    proxy: bool,
    model: str,
    instructions: str,
    prompt_cache_key: str,
    timeout: int,
) -> str:
    if model in COMPLETIONS_ONLY_MODELS and api != "completions":
        raise ValueError(
            f"{model} is completions-only; use --api completions or choose a non-Composer model"
        )
    token = bearer(proxy)
    if api == "responses":
        body: dict[str, Any] = {
            "model": model,
            "instructions": instructions,
            "input": [{"role": "user", "content": text}],
            "stream": True,
            "store": True,
            "prompt_cache_key": prompt_cache_key,
        }
    else:
        body = {
            "model": model,
            "messages": [
                {"role": "system", "content": instructions},
                {"role": "user", "content": text},
            ],
            "stream": True,
        }
    resp = requests.post(
        completion_url(api, proxy),
        headers=headers(token, proxy=proxy, model=model, prompt_cache_key=prompt_cache_key),
        json=body,
        stream=True,
        timeout=timeout,
    )
    if not resp.ok:
        raise RuntimeError(resp.text[:1200])
    if api == "responses":
        return stream_responses_text(resp)
    return stream_completions_text(resp)


def segment_text(line: str) -> str | None:
    try:
        seg = json.loads(line)
    except json.JSONDecodeError:
        print(f"socket_xai_rewrite.py: ignoring non-JSON line: {line[:80]!r}", file=sys.stderr)
        return None
    if seg.get("label", "speech") != "speech":
        return None
    text = str(seg.get("text") or "").strip()
    return text or None


def serve(ns: argparse.Namespace, instructions: str) -> None:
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
                    print(
                        rewrite_text(
                            text,
                            api=ns.api,
                            proxy=ns.proxy,
                            model=ns.model,
                            instructions=instructions,
                            prompt_cache_key=ns.prompt_cache_key,
                            timeout=ns.timeout,
                        ),
                        flush=True,
                    )
                except Exception as exc:
                    print(f"socket_xai_rewrite.py: {exc}", file=sys.stderr, flush=True)
    try:
        sock_path.unlink()
    except FileNotFoundError:
        pass


def resolve_instructions(ns: argparse.Namespace) -> str:
    if ns.instructions_file:
        return Path(ns.instructions_file).read_text(encoding="utf-8").strip()
    if ns.instructions:
        return ns.instructions
    return PROMPTS[ns.style]


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--socket", default=DEFAULT_SOCKET)
    parser.add_argument("--api", choices=("responses", "completions"), default=DEFAULT_API)
    parser.add_argument("--proxy", action="store_true", help="use cli-chat-proxy.grok.com + ~/.grok/auth.json")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--style", choices=sorted(PROMPTS), default="rp")
    parser.add_argument("--instructions")
    parser.add_argument("--instructions-file")
    parser.add_argument("--prompt-cache-key", default="", help="stable x-grok-conv-id / prompt cache key")
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--text", help="one-shot text instead of socket server")
    return parser.parse_args()


def main() -> int:
    ns = parse_args()
    if not ns.prompt_cache_key:
        ns.prompt_cache_key = str(uuid.uuid4())
    instructions = resolve_instructions(ns)
    if ns.text:
        print(
            rewrite_text(
                ns.text,
                api=ns.api,
                proxy=ns.proxy,
                model=ns.model,
                instructions=instructions,
                prompt_cache_key=ns.prompt_cache_key,
                timeout=ns.timeout,
            )
        )
        return 0
    serve(ns, instructions)
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except BrokenPipeError:
        raise SystemExit(141)
    except KeyboardInterrupt:
        raise
    except Exception as exc:
        print("socket_xai_rewrite.py: command failed", file=sys.stderr)
        print("", file=sys.stderr)
        print("what failed:", file=sys.stderr)
        print(f"  {exc}", file=sys.stderr)
        print("", file=sys.stderr)
        print("what you can try:", file=sys.stderr)
        print("  socket_xai_rewrite.py --help", file=sys.stderr)
        print("  socket_xai_rewrite.py --proxy --api completions --style rp --text 'hello'", file=sys.stderr)
        print(
            "  socket_xai_rewrite.py --proxy --api responses --model grok-4.3 --style rp --text 'hello'",
            file=sys.stderr,
        )
        raise SystemExit(1)
