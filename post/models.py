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
    # Anthropic only: "disabled" or "adaptive". Left unset, the request does not mention thinking
    # and the model follows its own default. Some models refuse "disabled".
    thinking: str | None = None


@dataclass(frozen=True, slots=True)
class DecisionModel:
    """A scoring endpoint. It has no generation, effort or sampling settings."""
    provider: Literal["openai", "openrouter"]
    name: str


@dataclass(frozen=True, slots=True)
class Reply:
    """Completed text plus the provider response, including token and cache details."""
    text: str
    raw: dict

    @property
    def id(self) -> str | None:
        return self.raw.get("id")

    @property
    def usage(self) -> dict:
        return self.raw.get("usage") or {}


class Refused(ValueError):
    """The provider answered, and said no. `reason` is its own explanation of the request."""

    def __init__(self, status, reason=""):
        self.status, self.reason = status, reason
        super().__init__(f"Provider HTTP {status}." + (f" {reason}" if reason else ""))


def _reason(raw):
    """The provider's sentence about a refused request, on one line and short enough to show."""
    try:
        error = json.loads(raw)["error"]
        text = error["message"] if isinstance(error, dict) else error
        return " ".join(text.split())[:240] if isinstance(text, str) else ""
    except (ValueError, KeyError, TypeError):
        return ""


LUNA = Model("openai", "gpt-6-luna", tier="priority")
HAIKU = Model("anthropic", "claude-haiku-5-5")
LUNA_DECISIONS = DecisionModel("openai", "gpt-6-luna")
JEV = DecisionModel("openrouter", "typesafe/jev-1.16")

_APIS = {
    "openai": ("api.openai.com", "/v1/", {"responses", "chat/completions", "decisions"}),
    "anthropic": ("api.anthropic.com", "/v1/", {"messages"}),
    "openrouter": ("openrouter.ai", "/api/v1/", {"chat/completions", "responses", "decisions"}),
}
_DEFAULT = {"openai": "responses", "anthropic": "messages", "openrouter": "chat/completions"}


def prompt(path: str) -> str:
    """Read a UTF-8 prompt relative to the Python file that uses it."""
    from ..core.files import read_prompt
    return read_prompt(Path(sys._getframe(1).f_globals["__file__"]).parent / path)


async def _some(reply, limit):
    data = bytearray()
    async for chunk in reply.aiter_bytes():
        data.extend(chunk[:limit - len(data)])
        if len(data) >= limit:
            break
    return bytes(data)


async def _request(host, path, headers, body):
    import httpx
    from ..shape.filters.cleanup import MAX_STREAM
    data = bytearray()
    try:
        async with asyncio.timeout(60), httpx.AsyncClient(trust_env=False, timeout=55) as client:
            async with client.stream("POST", "https://" + host + path, headers=headers, json=body) as reply:
                if reply.status_code != 200:
                    raise Refused(reply.status_code, _reason(await _some(reply, 16384)))
                async for chunk in reply.aiter_bytes():
                    if len(data) + len(chunk) > MAX_STREAM:
                        raise ValueError("Provider response was too large.")
                    data.extend(chunk)
    except (OSError, TimeoutError, httpx.HTTPError):
        raise RuntimeError("The provider did not finish the request.") from None
    return bytes(data)


def _api(model, api):
    if model.provider not in _APIS:
        raise ValueError("Choose an OpenAI, Anthropic or OpenRouter provider.")
    scoring = isinstance(model, DecisionModel)
    api = api or ("decisions" if scoring else _DEFAULT[model.provider])
    if (api not in _APIS[model.provider][2] or scoring != (api == "decisions")
            or not isinstance(model.name, str) or not model.name.strip()):
        raise ValueError("Choose a supported API and model of the same kind.")
    return api


def _headers(provider, extra):
    from ..core.signin.keys import load_key
    custom = {k.lower(): v for k, v in (extra or {}).items()}
    if set(custom).intersection({"authorization", "x-api-key", "host", "content-length", "transfer-encoding"}):
        raise ValueError("GRUVE supplies the destination and authentication headers.")
    if provider == "anthropic":
        return {"x-api-key": load_key(provider), "anthropic-version": "2023-06-01", **custom}
    return {"authorization": "Bearer " + load_key(provider), **custom}


async def request(model: Model | DecisionModel, body: dict, *, api=None, headers=None) -> dict:
    """Send a native JSON payload with GRUVE authentication and return the full reply.

    Use this for provider-specific tools, new arguments and typed decision questions.
    For streamed Responses the result is the verified completion event's response.
    """
    api = _api(model, api)
    host, prefix, _ = _APIS[model.provider]
    if body.get("model", model.name) != model.name:
        raise ValueError("Choose the model on Model or DecisionModel.")
    streaming = body.get("stream", False)
    if streaming and api != "responses":
        raise ValueError("Use a JSON reply for this API.")
    if api == "responses":
        body = {"store": False, **body}
    auth = _headers(model.provider, headers)
    if streaming:
        auth.setdefault("accept", "text/event-stream")
    from .transcript import plain
    raw = await _request(host, prefix + api, auth, plain(dict(body, model=model.name)))
    try:
        if streaming:
            from ..shape.filters.cleanup import _openai
            return _openai(BytesIO(raw), full=True)
        reply = json.loads(raw)
        if not isinstance(reply, dict) or reply.get("error"):
            raise ValueError
        return reply
    except (ValueError, KeyError, TypeError, AttributeError):
        raise ValueError("Malformed provider response.") from None


def _completed(api, reply):
    """Accept complete text only. Applications handling other forms can use request()."""
    try:
        if api == "messages":
            if reply.get("stop_reason") == "end_turn":
                return "".join(b["text"] for b in reply["content"] if b["type"] == "text")
        elif api == "chat/completions":
            first = reply["choices"][0]
            if first["finish_reason"] == "stop" and not first["message"].get("refusal"):
                return first["message"]["content"]
        elif reply.get("status") == "completed":
            messages = [m for m in reply["output"] if m["type"] == "message"]
            if messages and all(m.get("status", "completed") == "completed" for m in messages):
                blocks = [b for m in messages for b in m["content"]]
                if all(b["type"] == "output_text" for b in blocks):
                    return "".join(b["text"] for b in blocks)
    except (TypeError, AttributeError, IndexError, KeyError):
        pass
    raise RuntimeError("The provider returned an incomplete answer.")


async def respond(model: Model, text: str, *, instructions="", history=(), headers=None,
                  body=None, api=None) -> Reply:
    """Generate text with optional prior messages and native request overrides.

    History is a sequence of role/content dictionaries, before the new text.
    A top-level body field replaces the default. None removes a default.
    """
    from ..shape.filters.cleanup import MAX_INPUT
    from .transcript import plain
    if not isinstance(model, Model):
        raise TypeError("Use score or request with a DecisionModel.")
    api = _api(model, api)
    if not isinstance(text, str) or len(text.encode()) > MAX_INPUT:
        raise ValueError("Expected text of at most 256 KiB.")
    if not isinstance(instructions, str) or isinstance(history, (str, bytes, dict)):
        raise TypeError("Provide instructions as text and history as a sequence of messages.")
    messages = [plain(item) for item in history]
    if not all(isinstance(m, dict) and "role" in m for m in messages):
        raise ValueError("History needs role/content messages.")
    messages.append(dict(role="user", content=text))
    if api == "responses":
        payload = dict(input=messages, instructions=instructions, stream=True, store=False,
                       service_tier=model.tier, reasoning=dict(effort=model.effort))
    elif api == "messages":
        payload = dict(messages=messages, system=instructions, max_tokens=16000,
                       output_config=dict(effort=model.effort))
        if model.thinking:
            payload["thinking"] = dict(type=model.thinking)
        if model.name.startswith("claude-haiku-4-5"):
            payload.pop("output_config")
            payload.pop("thinking", None)
        if model.tier != "default":
            payload["service_tier"] = model.tier
    else:
        if instructions:
            messages.insert(0, dict(role="system", content=instructions))
        payload = dict(messages=messages)
        if model.provider == "openai":
            payload.update(reasoning_effort=model.effort, service_tier=model.tier, store=False)
    for name, val in (body or {}).items():
        if val is None:
            payload.pop(name, None)
        else:
            payload[name] = plain(val)
    result = await request(model, payload, headers=headers, api=api)
    content = _completed(api, result)
    if not isinstance(content, str) or not content.strip() or "\x00" in content:
        raise RuntimeError("The provider returned no usable text.")
    return Reply(content, result)


async def ask(model: Model, text: str, *, instructions="", history=(), headers=None, body=None, api=None) -> str:
    """Return just the text from respond()."""
    return (await respond(model, text, instructions=instructions, history=history,
                          headers=headers, body=body, api=api)).text


async def score(model: DecisionModel, text: str, **questions: str) -> dict[str, float]:
    """Answer named yes/no questions together. Return their probabilities without a cutoff."""
    return await judge(model, text, questions)


async def judge(model: DecisionModel, text, questions, *, headers=None, body=None) -> dict[str, float]:
    """Score a mapping of questions using the same evidence. Preserve every probability."""
    from ..shape.luna.client import probabilities, Unavailable
    if not questions or not all(isinstance(x, str) and x.strip() for x in (*questions, *questions.values())):
        raise ValueError("Supply named questions with nonempty instructions.")
    # Preserve existing score(Model(...)) programs while keeping new APIs and menus distinct.
    if isinstance(model, Model):
        model = DecisionModel(model.provider, model.name)
    if model.provider == "openai":
        payload = dict(input=text, questions=[
            dict(type="predicate", name=key, instructions=instruction) for key, instruction in questions.items()
        ])
    elif model.provider == "openrouter":
        payload = dict(state=text, questions={
            key: dict(type="noul", instructions=instruction) for key, instruction in questions.items()
        })
    else:
        raise ValueError("Choose an OpenAI or OpenRouter Decisions model.")
    reply = await request(model, {**payload, **(body or {})}, headers=headers)
    try:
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
    except (ValueError, TypeError, KeyError, OverflowError, Unavailable):
        raise ValueError("Invalid Decisions response.") from None


async def rank(model: DecisionModel, text, candidates, *, rubric, headers=None, body=None) -> dict[str, float]:
    """Score named candidates independently. A rubric can be text or a function of each candidate."""
    labels = list(candidates)
    prompts = {f"c{i}": rubric(item) if callable(rubric) else f"{rubric}\nCandidate: {item}"
               for i, item in enumerate(candidates.values())}
    results = await judge(model, text, prompts, headers=headers, body=body)
    pairs = [(label, results[f"c{i}"]) for i, label in enumerate(labels)]
    return dict(sorted(pairs, key=lambda pair: -pair[1]))
