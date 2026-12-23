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
    blocks = [block for item in response.get("output") or [] if isinstance(item, dict)
              for block in item.get("content") or [] if isinstance(block, dict)
              and block.get("type", "output_text") == "output_text"]  # Not the model's reasoning.
    if not all(isinstance(block.get("text"), str) for block in blocks):
        raise RuntimeError("a part of the answer has no text")
    return "".join(block["text"] for block in blocks).strip()


def read_stream(lines) -> tuple[str, str]:
    """The text and the id of a streamed response. Part of an answer is no answer: it might be pasted or carried out.

    So an event that cannot be read is an error, and the whole text at the end counts more than its pieces.
    """
    kind = response_id = ""
    parts: list[str] = []
    response: dict[str, Any] = {}
    whole = False
    for line in lines:
        if not line:
            kind = ""  # An event ends here.
            continue
        field, _, value = line.decode("utf-8").partition(":")
        value = value.strip()
        if field == "event":
            kind = value
        if field != "data":
            continue
        if value == "[DONE]":
            whole = True
            break
        try:
            event = json.loads(value)
        except json.JSONDecodeError:
            event = None
        if not isinstance(event, dict):
            raise RuntimeError(f"part of the answer cannot be read: {value[:200]}")
        what = "error" if event.get("error") else event.get("type") or kind
        if what == "response.output_text.delta":
            if not isinstance(event.get("delta"), str):
                raise RuntimeError(f"part of the answer cannot be read: {value[:200]}")
            parts.append(event["delta"])
        elif what in ("response.completed", "response.done"):
            response = event.get("response")
            if not isinstance(response, dict):
                raise RuntimeError(f"the end of the answer cannot be read: {value[:200]}")
            if response.get("status", "completed") != "completed":
                raise RuntimeError(f"the model stopped before the end of its answer: {response}")
            response_id, whole = str(response.get("id") or ""), True
            break  # Whatever happens to the connection now, the answer is complete.
        elif what == "response.incomplete":
            raise RuntimeError(f"the model stopped before the end of its answer: {event.get('response')}")
        elif what in ("response.failed", "error"):
            raise RuntimeError(str(event.get("message") or event))
    if not whole:
        raise RuntimeError("the connection ended before the end of the answer")
    return whole_text(response) or "".join(parts).strip(), response_id


def respond(body: dict[str, Any], timeout: float) -> tuple[str, str]:
    answer = requests.post(URL, json={**body, "stream": True}, stream=True, timeout=timeout,
                           headers={"Authorization": f"Bearer {bearer()}", "Accept": "text/event-stream",
                                    "User-Agent": "gruve/0.1"})
    if not answer.ok:
        raise RuntimeError(answer.text[:1200])
    return read_stream(answer.iter_lines())  # As bytes: decoded text would also be split at U+2028, inside an answer.


def rewrite(text: str, *, model: str, instructions: str, cache_key: str, timeout: float = 120) -> str:
    """`cache_key` stays the same for one session, so the instructions are cached at xAI."""
    return respond({
        "model": model,
        "instructions": instructions,
        "input": [{"role": "user", "content": text}],
        "store": False,
        "prompt_cache_key": cache_key,
    }, timeout)[0]
