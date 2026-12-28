"""Explicit, cancellable model calls. Nothing is sent by opening a source file."""
from __future__ import annotations

import asyncio
from dataclasses import dataclass
from io import BytesIO
import json
from math import isfinite
from pathlib import Path
import sys
from typing import Literal


@dataclass(frozen=True, slots=True)
class Model:
    """Keep provider, model name and generation settings together at the call site."""
    provider: Literal["openai", "anthropic", "openrouter"]
    name: str
    effort: str = "low"
    tier: str = "default"
    thinking: str = "disabled"


LUNA = Model("openai", "gpt-6-luna", tier="priority")
HAIKU = Model("anthropic", "claude-haiku-5-5")
JEV = Model("openrouter", "typesafe/jev-1.16")


def prompt(path: str) -> str:
    """Read a UTF-8 prompt relative to the Python file that uses it."""
    from ..core.files import read_prompt
    return read_prompt(Path(sys._getframe(1).f_globals["__file__"]).parent / path)


async def _request(host, path, headers, body):
    import httpx
    from ..shape.filters.cleanup import MAX_STREAM
    data = bytearray()
    try:
        async with asyncio.timeout(60), httpx.AsyncClient(trust_env=False, timeout=55) as client:
            async with client.stream("POST", "https://" + host + path, headers=headers, json=body) as reply:
                if reply.status_code != 200:
                    raise ValueError(f"Provider HTTP {reply.status_code}.")
                async for chunk in reply.aiter_bytes():
                    if len(data) + len(chunk) > MAX_STREAM:
                        raise ValueError("Provider response was too large.")
                    data.extend(chunk)
    except (OSError, TimeoutError, httpx.HTTPError):
        raise RuntimeError("The provider did not finish the request.") from None
    return bytes(data)


async def ask(model: Model, text: str, *, instructions: str) -> str:
    """Request text from OpenAI or Anthropic. Pass any instructions, including prompt('notes.md')."""
    from ..shape.filters import cleanup
    if model.provider == "anthropic" and model.tier != "default":
        raise ValueError("Choose the default service tier for Anthropic.")
    if not isinstance(text, str) or len(text.encode()) > cleanup.MAX_INPUT:
        raise ValueError("Expected text of at most 256 KiB.")
    request = cleanup._request(model.provider, model.name, instructions, text, model.effort,
                               model.thinking, model.tier)
    reply = BytesIO(await _request(*request))
    return cleanup._openai(reply) if model.provider == "openai" else cleanup._anthropic(reply)


async def score(model: Model, text: str, **questions: str) -> dict[str, float]:
    """Return named Decisions probabilities. Your function chooses how to use the evidence."""
    from ..core.signin.keys import load_key
    from ..shape.luna.client import probabilities
    if not questions or not all(isinstance(x, str) and x.strip() for x in questions.values()):
        raise ValueError("Supply named questions with nonempty instructions.")
    if model.provider == "openai":
        target = "api.openai.com", "/v1/decisions"
        body = dict(model=model.name, input=text, questions=[
            dict(type="predicate", name=key, instructions=instruction) for key, instruction in questions.items()
        ])
    elif model.provider == "openrouter":
        target = "openrouter.ai", "/api/v1/decisions"
        body = dict(model=model.name, state=text, questions={
            key: dict(type="noul", instructions=instruction) for key, instruction in questions.items()
        })
    else:
        raise ValueError("Choose an OpenAI or OpenRouter Decisions model.")
    headers = {"Authorization": "Bearer " + load_key(model.provider)}
    raw = await _request(*target, headers, body)
    try:
        reply = json.loads(raw)
        if not isinstance(reply, dict) or reply.get("error"):
            raise ValueError
        if model.provider == "openai":
            return probabilities(reply, questions)
        answers = reply["answers"]
        if not isinstance(answers, dict) or answers.keys() != questions.keys():
            raise ValueError
        result = {}
        for key, answer in answers.items():
            p = answer["noul"]
            if answer["type"] != "noul" or type(p) not in (float, int) or not isfinite(p) or not 0 <= p <= 1:
                raise ValueError
            result[key] = float(p)
        return result
    except (ValueError, TypeError, KeyError, OverflowError):
        raise ValueError("Invalid Decisions response.") from None
