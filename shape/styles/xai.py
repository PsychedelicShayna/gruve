"""Ask a model at xAI, and get its answer as text."""
from __future__ import annotations

import json
import os
from typing import Any

import requests

from ...core.signin.xai import access_token

URL = "https://api.x.ai/v1/responses"


def bearer() -> str:
    """An API key from the environment, or otherwise GRUVE's own sign-in."""
    return os.environ.get("XAI_API_KEY") or os.environ.get("GROK_API_KEY") or access_token()


def whole_text(response: dict[str, Any]) -> str:
    return "".join(
        block["text"]
        for item in response.get("output") or [] if isinstance(item, dict)
        for block in item.get("content") or [] if isinstance(block, dict) and isinstance(block.get("text"), str)
    ).strip()


def read_stream(lines) -> tuple[str, str]:
    """The text and the id of a streamed response. Part of an answer is no answer: it might be pasted or carried out."""
    kind = response_id = ""
    parts: list[str] = []
    response: dict[str, Any] = {}
    whole = False
    for line in lines:
        if line and line.startswith("event: "):
            kind = line[7:].strip()
        if not line or not line.startswith("data: "):
            continue
        if line[6:] == "[DONE]":
            whole = True
            break
        try:
            event = json.loads(line[6:])
        except json.JSONDecodeError:
            continue
        if not isinstance(event, dict):
            continue
        what = event.get("type") or kind
        if what == "response.output_text.delta" and isinstance(event.get("delta"), str):
            parts.append(event["delta"])
        elif what == "response.completed" and isinstance(event.get("response"), dict):
            response, whole = event["response"], True
            response_id = str(response.get("id") or "")
        elif what == "response.incomplete":
            raise RuntimeError(f"the model stopped before the end of its answer: {event.get('response')}")
        elif what in ("response.failed", "error"):
            raise RuntimeError(str(event.get("message") or event))
    if not whole:
        raise RuntimeError("the connection ended before the end of the answer")
    return "".join(parts).strip() or whole_text(response), response_id


def respond(body: dict[str, Any], timeout: float) -> tuple[str, str]:
    answer = requests.post(URL, json={**body, "stream": True}, stream=True, timeout=timeout,
                           headers={"Authorization": f"Bearer {bearer()}", "Accept": "text/event-stream",
                                    "User-Agent": "gruve/0.1"})
    if not answer.ok:
        raise RuntimeError(answer.text[:1200])
    answer.encoding = "utf-8"
    return read_stream(answer.iter_lines(decode_unicode=True))


def rewrite(text: str, *, model: str, instructions: str, cache_key: str, timeout: float = 120) -> str:
    """`cache_key` stays the same for one session, so the instructions are cached at xAI."""
    return respond({
        "model": model,
        "instructions": instructions,
        "input": [{"role": "user", "content": text}],
        "store": False,
        "prompt_cache_key": cache_key,
    }, timeout)[0]
