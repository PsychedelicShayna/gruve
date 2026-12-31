"""Endpoints: where a request goes, which protocol it speaks and which sign-in pays for it.

    from gruve.post import Conversation, Effort, endpoints

    chat = Conversation(system="Fix the spelling. Return only the text.")
    chat.append_user("teh cat")
    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", effort=Effort.LOW)

`print(endpoints.ANTHROPIC_MESSAGES)` says where that goes. The same call works on every endpoint here.
The endpoint turns your conversation into its protocol's JSON and reads the answer back.

Nothing is hidden behind that:

    body = endpoint.payload(chat, model=...)   # the exact JSON that send() would post
    raw = await endpoint.post(body, headers={...})   # your JSON, GRUVE's sign-in, nothing added
    reply = endpoint.read(raw)                 # the provider's JSON as a Reply

Make your own endpoint by calling a class with another address:

    LOCAL = OpenAIEndpoint("My server", "http://localhost:8080/v1/chat/completions",
                           protocol=Protocol.CHAT_COMPLETIONS, signin=Anonymous())
"""
from __future__ import annotations

from abc import ABC, abstractmethod
import asyncio
import base64
from dataclasses import dataclass, field
from enum import Enum
import hashlib
import json
from math import isfinite
import os
from pathlib import Path
import subprocess
import sys
from time import monotonic, time

from .conversation import Conversation, Role, Turn

MAX_REPLY = 32 * 1024 * 1024
SECONDS = 60


class Protocol(str, Enum):
    """The shape of the JSON an endpoint takes. An endpoint has exactly one."""
    MESSAGES = "Messages"
    RESPONSES = "Responses"
    CHAT_COMPLETIONS = "Chat completions"
    DECISIONS = "Decisions"


class Effort(str, Enum):
    """How hard the model reasons. Not every model takes every level. `check()` knows."""
    NONE = "none"
    MINIMAL = "minimal"
    LOW = "low"
    MEDIUM = "medium"
    HIGH = "high"
    XHIGH = "xhigh"
    MAX = "max"


class Thinking(str, Enum):
    """Anthropic's thinking switch. Leave it out and the model follows its own default."""
    DISABLED = "disabled"
    ADAPTIVE = "adaptive"


class Tier(str, Enum):
    """The provider's service tier: how fast, and what it costs. Each endpoint takes its own few."""
    AUTO = "auto"
    DEFAULT = "default"
    FLEX = "flex"
    PRIORITY = "priority"
    SCALE = "scale"
    FAST = "fast"
    ULTRAFAST = "ultrafast"
    STANDARD_ONLY = "standard_only"


class PostError(Exception):
    """Every error of this module. Its message describes the request, never your text."""


class Unsupported(PostError, ValueError):
    """A setting this endpoint or model does not take. Raised before anything is sent.

    The message names the setting and says what to use instead.
    """


class Refused(PostError):
    """The provider answered and said no. `status` is the HTTP code, `reason` its own sentence."""

    def __init__(self, endpoint, status, reason=""):
        self.endpoint, self.status, self.reason = endpoint, status, reason
        super().__init__(f"{endpoint} refused the request (HTTP {status})." + (f" It said: {reason}" if reason else ""))


class Incomplete(PostError):
    """The provider answered, but not with a finished text. The message says how it stopped."""


class Unreachable(PostError):
    """The request did not get an answer: no connection, a timeout or an unreadable reply."""


class NoSignIn(PostError):
    """The sign-in an endpoint needs is not there. The message says how to add it."""


# ---- Sign-ins: who pays ----------------------------------------------------------------------


class SignIn(ABC):
    """Where an endpoint gets its credentials. Subclass it for a provider GRUVE does not know."""

    @abstractmethod
    def headers(self, *, fresh: bool = False) -> dict:
        """The HTTP headers that authenticate one request. `fresh` skips anything remembered."""

    @abstractmethod
    def __str__(self) -> str:
        """A few words for `print(endpoint)`, such as "the saved openai key"."""


@dataclass(frozen=True)
class Key(SignIn):
    """An API key saved with `gruve keys set <provider>`. It is read for each request."""
    provider: str
    header: str = "authorization"   # Anthropic uses "x-api-key".

    def headers(self, *, fresh=False):
        from ..core.signin.keys import load_key
        try:
            key = load_key(self.provider)
        except RuntimeError:
            raise NoSignIn(f"No {self.provider} key is saved. Add one with: gruve keys set {self.provider}") from None
        return {self.header: key if self.header != "authorization" else "Bearer " + key}

    def __str__(self):
        return f"the saved {self.provider} key"


def _expiry(token):
    """When a JWT expires, or 0 when the token says nothing about it."""
    try:
        part = token.split(".")[1]
        return float(json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))["exp"])
    except (IndexError, KeyError, ValueError, TypeError):
        return 0.0


@dataclass(frozen=True)
class TokenCommand(SignIn):
    """A program that prints a bearer token, for a sign-in that another tool owns.

    command: what to run, for example ("npi", "token", "openai-codex"). It gets 30 seconds.
    label:   a few words for `print(endpoint)`.
    cache:   keep the token in your runtime folder ($XDG_RUNTIME_DIR, in memory, readable only by
             you) until two minutes before it expires. Only a token that states its expiry is
             kept. Without this the program runs for every request, which can take a second.
    """
    command: tuple
    label: str = ""
    cache: bool = False

    def __post_init__(self):
        object.__setattr__(self, "command", tuple(self.command))

    def _file(self):
        runtime = os.environ.get("XDG_RUNTIME_DIR")
        if not self.cache or not runtime:
            return None
        name = hashlib.sha256("\0".join(self.command).encode()).hexdigest()[:24]
        return Path(runtime) / "gruve" / "tokens" / name

    def headers(self, *, fresh=False):
        file = self._file()
        if file and not fresh:
            try:
                kept = file.read_text().strip()
                if _expiry(kept) > time() + 120:
                    return {"authorization": "Bearer " + kept}
            except OSError:
                pass
        try:
            done = subprocess.run(self.command, capture_output=True, text=True, timeout=30)
        except (OSError, subprocess.TimeoutExpired):
            raise NoSignIn(f"Could not run `{' '.join(self.command)}` to sign in.") from None
        token = done.stdout.strip()
        if done.returncode or not token or any(c.isspace() for c in token):
            raise NoSignIn(f"`{' '.join(self.command)}` did not print a token. Sign in with that tool first.")
        if file and _expiry(token) > time() + 120:
            try:
                file.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
                scratch = file.with_name(file.name + f".{os.getpid()}")
                with os.fdopen(os.open(scratch, os.O_WRONLY | os.O_CREAT | os.O_TRUNC | os.O_NOFOLLOW, 0o600), "w") as out:
                    out.write(token)
                scratch.replace(file)
            except OSError:
                pass  # Keeping it is only for speed.
        return {"authorization": "Bearer " + token}

    def __str__(self):
        return self.label or f"a token from `{' '.join(self.command)}`"


@dataclass(frozen=True)
class Anonymous(SignIn):
    """No credentials, for a server of your own."""

    def headers(self, *, fresh=False):
        return {}

    def __str__(self):
        return "no sign-in"


# ---- What comes back -------------------------------------------------------------------------


@dataclass(frozen=True)
class Usage:
    """Token counts under the same names for every protocol. Zero when the provider said nothing.

    input:         every token of the request, cached or not.
    output:        every token of the answer, thinking included.
    cached:        input tokens the provider read from its cache. Above zero means the cache worked.
    cache_written: input tokens the provider stored in its cache for next time.
    thinking:      output tokens spent on reasoning.
    """
    input: int = 0
    output: int = 0
    cached: int = 0
    cache_written: int = 0
    thinking: int = 0


@dataclass(frozen=True)
class Reply:
    """One finished answer.

    text:     what the model wrote.
    turn:     the same as an assistant Turn, ready for `chat.append(reply.turn)`.
    id:       the provider's id of this answer. Pass it as `previous=` to continue a stored
              Responses conversation.
    usage:    a Usage.
    raw:      the provider's own JSON, untouched.
    endpoint: the endpoint that answered.
    model:    the model the provider says it used.
    seconds:  how long the request took.
    """
    text: str
    id: str | None
    usage: Usage
    raw: dict = field(repr=False)
    endpoint: "Endpoint" = field(repr=False)
    model: str = ""
    seconds: float = 0.0

    @property
    def turn(self) -> Turn:
        return Turn(Role.ASSISTANT, self.text, meta={"model": self.model, "id": self.id, "endpoint": self.endpoint.name})


# ---- The one place that touches the network ---------------------------------------------------


async def _exchange(url: str, headers: dict, body: dict) -> tuple[int, str, bytes]:
    """POST JSON and return the status, the content type and the body. Tests replace this."""
    import httpx
    data = bytearray()
    try:
        async with asyncio.timeout(SECONDS), httpx.AsyncClient(trust_env=False, timeout=SECONDS - 5) as client:
            async with client.stream("POST", url, headers=headers, json=body) as reply:
                async for chunk in reply.aiter_bytes():
                    if len(data) + len(chunk) > MAX_REPLY:
                        raise Unreachable("The provider's reply was too large to read.")
                    data.extend(chunk)
                return reply.status_code, reply.headers.get("content-type", ""), bytes(data)
    except (OSError, TimeoutError, httpx.HTTPError):
        raise Unreachable(f"No answer from {url.split('/')[2]} within {SECONDS} seconds.") from None


def _reason(raw):
    """The provider's sentence about a refused request, on one line and short enough to show."""
    try:
        data = json.loads(raw)
        error = data.get("error", data.get("detail"))
        text = error["message"] if isinstance(error, dict) else error
        return " ".join(text.split())[:300] if isinstance(text, str) else ""
    except (ValueError, KeyError, TypeError, AttributeError):
        return ""


def _events(raw):
    for block in raw.replace(b"\r\n", b"\n").split(b"\n\n"):
        data = b"\n".join(line[5:].removeprefix(b" ") for line in block.split(b"\n") if line.startswith(b"data:"))
        if data and data != b"[DONE]":
            yield json.loads(data)


def _streamed_response(name, raw):
    """The finished response of a streamed Responses reply."""
    parts = []
    for event in _events(raw):
        kind = event.get("type", "")
        if kind == "response.output_text.delta":
            parts.append(event["delta"])
        elif kind in ("error", "response.failed", "response.incomplete") or event.get("error"):
            reason = _reason(json.dumps(event)) or _reason(json.dumps(event.get("response") or {}))
            raise Incomplete(f"{name}: the stream ended with {kind or 'an error'}." + (f" It said: {reason}" if reason else ""))
        elif kind == "response.completed":
            final = event["response"]
            if not any(item.get("type") == "message" for item in final.get("output") or ()) and parts:
                # Some servers leave the finished text out of the last event. The pieces have it.
                final["output"] = [{"type": "message", "role": "assistant", "status": "completed",
                                    "content": [{"type": "output_text", "text": "".join(parts)}]}]
            return final
    raise Incomplete(f"{name}: the stream ended before the answer was complete.")


class _Destination:
    """What text endpoints and decision endpoints share: an address, a sign-in and `post`."""
    protocol: Protocol

    def __init__(self, name: str, url: str, signin: SignIn, *, headers: dict | None = None):
        if not url.startswith(("https://", "http://")):
            raise ValueError("An endpoint's url is the full address, starting with https://")
        self.name, self.url, self.signin = name, url, signin
        self.headers = dict(headers or {})

    def __str__(self):
        return f"{self.name}: POST {self.url} · {self.protocol.value} protocol · paid by {self.signin}"

    def __repr__(self):
        return f"<{type(self).__name__} {self}>"

    async def post(self, body: dict, *, headers: dict | None = None) -> dict:
        """Post your own JSON with this endpoint's sign-in and return the provider's JSON.

        Nothing is added to `body` and nothing in it is checked. `headers` are added to the
        request and win over GRUVE's. A streamed Responses reply ("stream": true) comes back as
        its finished response object. Raises Refused when the provider says no.
        """
        if not isinstance(body, dict):
            raise TypeError("post() takes the request body as a dictionary.")
        for attempt in (0, 1):
            signed = await asyncio.to_thread(self.signin.headers, fresh=bool(attempt))
            sent = {**signed, **self.headers, **(headers or {})}
            if body.get("stream"):
                sent.setdefault("accept", "text/event-stream")
            status, kind, raw = await _exchange(self.url, sent, body)
            # A remembered token can be stale. Ask its program once more before giving up.
            if status != 401 or attempt or not getattr(self.signin, "cache", False):
                break
        if status != 200:
            raise Refused(self.name, status, _reason(raw))
        try:
            if "text/event-stream" in kind or body.get("stream"):
                if self.protocol is not Protocol.RESPONSES:
                    raise Unreachable(f"{self.name}: post() reads a streamed reply only for Responses. Leave \"stream\" out.")
                return _streamed_response(self.name, raw)
            reply = json.loads(raw)
            if not isinstance(reply, dict):
                raise ValueError
            return reply
        except (ValueError, KeyError, TypeError):
            raise Unreachable(f"{self.name} sent a reply that is not the JSON this protocol uses.") from None


# ---- Text endpoints ---------------------------------------------------------------------------


def _choice(kind, value, setting):
    """A setting as its enum, or None. A wrong word is named with the words that exist."""
    if value is None or isinstance(value, kind):
        return value
    try:
        return kind(value)
    except ValueError:
        names = ", ".join(f"{kind.__name__}.{item.name}" for item in kind)
        raise Unsupported(f"{setting}={value!r} is not a value of {kind.__name__}. Choose one of {names}.") from None


def _names(items):
    words = [item.name for item in items]
    return " or ".join(filter(None, (", ".join(words[:-1]), words[-1])))


_BLOCK = {"type": "ephemeral"}


class Endpoint(_Destination, ABC):
    """One address that turns a Conversation into text. See the module text for the three ways to use it.

    name:     what errors and `print` call it, such as "Anthropic API".
    url:      the full address every request is posted to.
    protocol: which JSON it speaks. It follows from the address, so you never pass it to `send`.
    signin:   who pays: a Key, a TokenCommand or Anonymous.

    What a subclass states about itself, for `check()`:
    efforts, thinkings, tiers: the values the endpoint takes. An empty tuple means it takes none.
    system_turns: False when the server refuses a system turn in the middle. Then it is added
                  to the system prompt and one line says so.
    turn_cache:   False when `Turn.cache` cannot be sent. Then it is left out and one line says so.
    """
    efforts: tuple = tuple(Effort)
    thinkings: tuple = ()
    tiers: tuple = ()
    system_turns: bool = True
    turn_cache: bool = True
    stores: bool = False     # Whether the provider can keep a conversation (store=, previous=).
    catalog: str = ""        # The provider's name in the saved model list, when it has one.
    example: str = "the-model-name"

    # -- Checks ---------------------------------------------------------------------------------

    def check(self, *, model: str, effort: Effort | None = None, thinking: Thinking | None = None,
              tier: Tier | None = None, cache: bool = False, max_tokens: int | None = None,
              store: bool = False, previous: str | None = None) -> None:
        """Raise Unsupported when this endpoint or model does not take a setting.

        `send()` and `payload()` call this first, so a wrong setting never costs a request. It uses
        what the endpoint itself rules out and, when the saved model list knows the model, what
        the provider reports for it. A model the list does not know is allowed.
        """
        if not isinstance(model, str) or not model.strip():
            raise Unsupported(f"{self.name}: model= is the model's name as the provider writes it, for example "
                              f"model={self.example!r}.")
        effort, thinking, tier = (_choice(Effort, effort, "effort"), _choice(Thinking, thinking, "thinking"),
                                  _choice(Tier, tier, "tier"))
        known = self._known(model)
        for setting, value, allowed, listed in (
                ("effort", effort, self.efforts, getattr(known, "efforts", None)),
                ("thinking", thinking, self.thinkings, getattr(known, "thinking", None)),
                ("tier", tier, self.tiers, None)):
            if value is None:
                continue
            if not allowed:
                raise Unsupported(f"{self.name} takes no {setting} setting. Leave {setting}= out.{self._instead(setting)}")
            if value not in allowed:
                raise Unsupported(f"{self.name} does not take {setting}={value.name}. It takes {_names(allowed)}.")
            if listed is not None and value.value not in listed:
                usable = [item for item in allowed if item.value in listed]
                if not usable:
                    raise Unsupported(f"{self.name}: {model} takes no {setting} setting. Leave {setting}= out.")
                raise Unsupported(f"{self.name}: {model} does not take {setting}={value.name}. It takes {_names(usable)}.")
        if max_tokens is not None and (type(max_tokens) is not int or max_tokens < 1):
            raise Unsupported(f"{self.name}: max_tokens= is a whole number above zero, or left out.")
        if (store or previous) and not self.stores:
            raise Unsupported(f"{self.name} does not keep conversations. Leave store= and previous= out and send the turns.")
        if previous is not None and not store:
            raise Unsupported(f"{self.name}: previous= continues a stored conversation, so pass store=True with it, "
                              "as on the request that returned that id.")
        if type(cache) is not bool:
            raise Unsupported(f"{self.name}: cache= is True or False.")

    def _instead(self, setting):
        return " Use effort= for reasoning." if setting == "thinking" and self.efforts else ""

    def _known(self, model):
        if not self.catalog:
            return None
        try:
            from . import catalog
            return catalog.find(self.catalog, model)
        except Exception:  # The saved list is a convenience. Without it nothing is ruled out.
            return None

    # -- Building the request -------------------------------------------------------------------

    def payload(self, conversation: Conversation, *, model: str, effort: Effort | None = None,
                thinking: Thinking | None = None, tier: Tier | None = None, cache: bool = False,
                max_tokens: int | None = None, store: bool = False, previous: str | None = None,
                body: dict | None = None) -> dict:
        """Exactly the JSON that `send()` would post. Look at it, change it, post it yourself.

        The arguments are those of `send()`. Nothing is sent.
        """
        if not isinstance(conversation, Conversation):
            raise TypeError("Pass a Conversation. Build one with Conversation(system=...) and append_user(...).")
        self.check(model=model, effort=effort, thinking=thinking, tier=tier, cache=cache, max_tokens=max_tokens,
                   store=store, previous=previous)
        system, turns = conversation.system, list(conversation.turns)
        if not turns and not previous:
            raise Unsupported(f"{self.name}: the conversation has no turns. Add one with chat.append_user(text).")
        if not self.system_turns and any(t.role is Role.SYSTEM for t in turns):
            extra = [t.content for t in turns if t.role is Role.SYSTEM]
            system = "\n\n".join(filter(None, [system, *extra]))
            turns = [t for t in turns if t.role is not Role.SYSTEM]
            _say(f"{self.name} takes no system turn in the middle. {len(extra)} of them moved into the system prompt.")
        if not self.turn_cache and any(t.cache for t in turns):
            turns = [Turn(t.role, t.content, False, t.meta) for t in turns]
            _say(f"{self.name} cannot cache up to a chosen turn. The cache marks on turns were left out. "
                 "cache=True still asks it to cache the whole prefix.")
        made = self._build(system, turns, model=model, effort=_choice(Effort, effort, "effort"),
                           thinking=_choice(Thinking, thinking, "thinking"), tier=_choice(Tier, tier, "tier"),
                           cache=cache, max_tokens=max_tokens, store=store, previous=previous)
        for key, value in (body or {}).items():
            if value is None:
                made.pop(key, None)
            else:
                made[key] = value
        return made

    @abstractmethod
    def _build(self, system, turns, *, model, effort, thinking, tier, cache, max_tokens, store, previous) -> dict:
        """The protocol's JSON for checked settings."""

    @abstractmethod
    def _parse(self, raw: dict) -> tuple[str, Usage]:
        """The finished text and the token counts of the protocol's reply, or Incomplete."""

    # -- Sending --------------------------------------------------------------------------------

    async def send(self, conversation: Conversation, *, model: str, effort: Effort | None = None,
                   thinking: Thinking | None = None, tier: Tier | None = None, cache: bool = False,
                   max_tokens: int | None = None, store: bool = False, previous: str | None = None,
                   headers: dict | None = None, body: dict | None = None) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed.

        model:      the model's name as this provider writes it.
        effort:     an Effort. Left out, the model uses its default.
        thinking:   a Thinking. Anthropic only.
        tier:       a Tier. Each endpoint's text says which it takes.
        cache:      True asks the provider to cache the whole request prefix, in this endpoint's
                    own way. `reply.usage.cached` shows whether it did.
        max_tokens: the most output tokens. Left out, the provider's default applies.
        store, previous: Responses only. store=True lets the provider keep the conversation.
                    previous=reply.id continues it, and then you send only the new turns.
        headers:    extra HTTP headers for this request.
        body:       top-level JSON fields to add or replace. A value of None removes a field.

        Any setting you leave out is not sent. A setting this endpoint or model does not take
        raises Unsupported before the request. A request the provider turns down raises Refused.
        """
        made = self.payload(conversation, model=model, effort=effort, thinking=thinking, tier=tier, cache=cache,
                            max_tokens=max_tokens, store=store, previous=previous, body=body)
        started = monotonic()
        raw = await self.post(made, headers=headers)
        return self.read(raw, seconds=monotonic() - started)

    def read(self, raw: dict, *, seconds: float = 0.0) -> Reply:
        """Turn the provider's JSON, as `post()` returns it, into a Reply."""
        try:
            text, usage = self._parse(raw)
        except (KeyError, TypeError, IndexError, AttributeError):
            raise Unreachable(f"{self.name} sent a reply that is not the JSON this protocol uses.") from None
        if not isinstance(text, str) or not text.strip() or "\x00" in text:
            raise Incomplete(f"{self.name}: the answer has no text.")
        ident = raw.get("id")
        return Reply(text, ident if isinstance(ident, str) else None, usage, raw, self,
                     raw.get("model") if isinstance(raw.get("model"), str) else "", seconds)


def _say(line):
    """One warning line on the console. A run goes on."""
    print("gruve.post: " + line, file=sys.stderr)


def _count(value):
    return value if type(value) is int and value >= 0 else 0


class _Messages:
    protocol = Protocol.MESSAGES

    def _build(self, system, turns, *, model, effort, thinking, tier, cache, max_tokens, store, previous):
        body = {"model": model, "max_tokens": max_tokens or 16000}
        if system:
            body["system"] = system
        body["messages"] = [
            {"role": t.role.value,
             "content": [{"type": "text", "text": t.content, "cache_control": dict(_BLOCK)}] if t.cache else t.content}
            for t in turns]
        if effort:
            body["output_config"] = {"effort": effort.value}
        if thinking:
            body["thinking"] = {"type": thinking.value}
        if tier:
            body["service_tier"] = tier.value
        if cache:
            body["cache_control"] = dict(_BLOCK)
        return body

    def _parse(self, raw):
        stop = raw.get("stop_reason")
        if stop not in ("end_turn", "stop_sequence"):
            raise Incomplete(f"{self.name}: the answer stopped early (stop_reason={stop}). "
                             + ("Raise max_tokens=." if stop == "max_tokens" else ""))
        text = "".join(block["text"] for block in raw["content"] if block["type"] == "text")
        used = raw.get("usage") or {}
        read, written = _count(used.get("cache_read_input_tokens")), _count(used.get("cache_creation_input_tokens"))
        details = used.get("output_tokens_details") or {}
        return text, Usage(_count(used.get("input_tokens")) + read + written, _count(used.get("output_tokens")),
                           read, written, _count(details.get("thinking_tokens")))


class _Responses:
    protocol = Protocol.RESPONSES
    stream = False        # The Codex endpoint answers only as a stream.

    def _build(self, system, turns, *, model, effort, thinking, tier, cache, max_tokens, store, previous):
        body = {"model": model}
        if system:
            body["instructions"] = system
        items = []
        for t in turns:
            part = {"type": "output_text" if t.role is Role.ASSISTANT else "input_text", "text": t.content}
            if t.cache:
                part["prompt_cache_breakpoint"] = {"mode": "explicit"}
                body["prompt_cache_options"] = {"mode": "explicit"}
            items.append({"role": t.role.value, "content": [part]})
        body["input"] = items
        body["store"] = bool(store)
        if self.stream:
            body["stream"] = True
        if previous:
            body["previous_response_id"] = previous
        if effort:
            body["reasoning"] = {"effort": effort.value}
        if tier:
            body["service_tier"] = tier.value
        if cache:
            body["prompt_cache_key"] = _cache_key(model, system)
        if max_tokens:
            body["max_output_tokens"] = max_tokens
        return body

    def _parse(self, raw):
        if raw.get("status") != "completed":
            why = (raw.get("incomplete_details") or {}).get("reason") or raw.get("status")
            raise Incomplete(f"{self.name}: the answer stopped early ({why}). "
                             + ("Raise max_tokens=." if why == "max_output_tokens" else ""))
        blocks = [b for item in raw["output"] if item["type"] == "message" for b in item["content"]]
        if any(b["type"] == "refusal" for b in blocks):
            raise Incomplete(f"{self.name}: the model declined to answer.")
        text = "".join(b["text"] for b in blocks if b["type"] == "output_text")
        used = raw.get("usage") or {}
        given, made = used.get("input_tokens_details") or {}, used.get("output_tokens_details") or {}
        return text, Usage(_count(used.get("input_tokens")), _count(used.get("output_tokens")),
                           _count(given.get("cached_tokens")), _count(given.get("cache_write_tokens")),
                           _count(made.get("reasoning_tokens")))


class _Chat:
    protocol = Protocol.CHAT_COMPLETIONS
    effort_style = "reasoning_effort"   # OpenRouter writes {"reasoning": {"effort": ...}}.
    cache_style = "key"                 # OpenRouter marks the content, as Anthropic does.

    def _build(self, system, turns, *, model, effort, thinking, tier, cache, max_tokens, store, previous):
        messages = [{"role": "system", "content": system}] if system else []
        last = len(turns) - 1
        for index, t in enumerate(turns):
            marked = t.cache or (cache and self.cache_style == "blocks" and index == last)
            content = [{"type": "text", "text": t.content, "cache_control": dict(_BLOCK)}] if marked else t.content
            messages.append({"role": t.role.value, "content": content})
        body = {"model": model, "messages": messages}
        if effort:
            if self.effort_style == "reasoning_effort":
                body["reasoning_effort"] = effort.value
            else:
                body["reasoning"] = {"effort": effort.value}
        if tier:
            body["service_tier"] = tier.value
        if cache and self.cache_style == "key":
            body["prompt_cache_key"] = _cache_key(model, system)
        if max_tokens:
            body["max_completion_tokens" if self.effort_style == "reasoning_effort" else "max_tokens"] = max_tokens
        return body

    def _parse(self, raw):
        first = raw["choices"][0]
        if first.get("finish_reason") != "stop":
            why = first.get("finish_reason")
            raise Incomplete(f"{self.name}: the answer stopped early (finish_reason={why}). "
                             + ("Raise max_tokens=." if why == "length" else ""))
        if first["message"].get("refusal"):
            raise Incomplete(f"{self.name}: the model declined to answer.")
        used = raw.get("usage") or {}
        given, made = used.get("prompt_tokens_details") or {}, used.get("completion_tokens_details") or {}
        return first["message"]["content"], Usage(
            _count(used.get("prompt_tokens")), _count(used.get("completion_tokens")), _count(given.get("cached_tokens")),
            _count(given.get("cache_write_tokens")), _count(made.get("reasoning_tokens")))


def _cache_key(model, system):
    """The same model and system prompt give the same key, so repeated requests reach the same cache."""
    return "gruve-" + hashlib.sha256(f"{model}\0{system or ''}".encode()).hexdigest()[:24]


_OPENAI_EFFORTS = (Effort.NONE, Effort.MINIMAL, Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH)


class AnthropicEndpoint(_Messages, Endpoint):
    """Anthropic's Messages API, paid by your Anthropic API key.

    system:     sent as the top-level `system` field.
    effort:     LOW, MEDIUM, HIGH, XHIGH or MAX, as `output_config.effort`. Older models take none.
    thinking:   ADAPTIVE or DISABLED. Many current models refuse DISABLED. Leave it out and lower
                the effort.
    tier:       AUTO or STANDARD_ONLY.
    cache=True: one automatic cache point at the end of the request (`cache_control`).
    Turn.cache: a cache point on that turn. Anthropic takes at most four.
    max_tokens: Messages requires it. Left out, GRUVE sends 16000.
    A system turn in the middle is sent where it stands. It has to follow a user turn.
    Fast mode and other new fields: pass them with body=, for example body={"speed": "fast"}.
    """
    efforts = (Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH, Effort.MAX)
    thinkings = (Thinking.ADAPTIVE, Thinking.DISABLED)
    tiers = (Tier.AUTO, Tier.STANDARD_ONLY)
    catalog = "anthropic"
    example = "claude-haiku-5-5"

    def __init__(self, name="Anthropic API", url="https://api.anthropic.com/v1/messages", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("anthropic", header="x-api-key"),
                         headers={"anthropic-version": "2023-06-01", **(headers or {})})


class OpenAIEndpoint(Endpoint):
    """OpenAI's API, or a server that speaks the same protocol, paid by your OpenAI API key.

    Pass protocol=Protocol.RESPONSES (the default) or Protocol.CHAT_COMPLETIONS with the address.

    system:     `instructions` for Responses, a first system message for Chat completions.
    effort:     NONE to XHIGH, as `reasoning.effort` or `reasoning_effort`.
    thinking:   not taken. It is an Anthropic setting.
    tier:       AUTO, DEFAULT, FLEX, PRIORITY, SCALE or FAST, as `service_tier`.
    cache=True: a `prompt_cache_key` made from the model and the system prompt, so repeated
                requests reach the same cache. OpenAI caches a long shared prefix by itself.
    Turn.cache: Responses only: an explicit cache point on that turn.
    max_tokens: `max_output_tokens` for Responses, `max_completion_tokens` for Chat completions.
    store, previous: Responses only. store=True keeps the answer at OpenAI, and previous=reply.id
                continues from it. Left out, nothing is stored.
    """
    efforts = _OPENAI_EFFORTS
    tiers = (Tier.AUTO, Tier.DEFAULT, Tier.FLEX, Tier.PRIORITY, Tier.SCALE, Tier.FAST)
    catalog = "openai"
    example = "gpt-6-luna"

    def __new__(cls, name="OpenAI API", url="https://api.openai.com/v1/responses", signin=None, *,
                protocol=Protocol.RESPONSES, headers=None):
        if not issubclass(cls, (_Responses, _Chat)):
            cls = _two_protocols(cls, protocol)
        return super().__new__(cls)

    def __init__(self, name="OpenAI API", url="https://api.openai.com/v1/responses", signin=None, *,
                 protocol=Protocol.RESPONSES, headers=None):
        super().__init__(name, url, signin or Key("openai"), headers=headers)
        self.stores = self.protocol is Protocol.RESPONSES
        self.turn_cache = self.protocol is Protocol.RESPONSES


class CodexEndpoint(_Responses, Endpoint):
    """The Codex endpoint of a ChatGPT subscription. Responses protocol, with its own limits.

    It is paid by the subscription, not by an API key. GRUVE has no sign-in of its own for it:
    the token comes from a program, by default `npi token openai-codex`. Pass another
    TokenCommand as signin= when a different tool owns your sign-in.

    effort:     NONE to XHIGH.
    tier:       PRIORITY or ULTRAFAST. It refuses FLEX and FAST.
    cache=True: a `prompt_cache_key`, as on the OpenAI API.
    Turn.cache: not available. The mark is left out and one line says so.
    store, previous: not available. This endpoint never stores, so send the turns each time.
    It answers only as a stream. `send()` and `post()` read the stream to its end for you.
    """
    efforts = _OPENAI_EFFORTS
    tiers = (Tier.PRIORITY, Tier.ULTRAFAST)
    stream = True
    turn_cache = False
    example = "gpt-6-luna"

    def __init__(self, name="Codex subscription", url="https://chatgpt.com/backend-api/codex/responses",
                 signin=None, *, headers=None):
        super().__init__(name, url, signin or TokenCommand(("npi", "token", "openai-codex"),
                                                          "the ChatGPT subscription (npi token openai-codex)",
                                                          cache=True), headers=headers)


class OpenRouterEndpoint(Endpoint):
    """OpenRouter, paid by your OpenRouter API key. Model names carry the maker: "openai/gpt-6-luna".

    Pass protocol=Protocol.CHAT_COMPLETIONS (the default) or Protocol.RESPONSES with the address.

    effort:     any Effort, as `reasoning.effort`. OpenRouter maps it for the model.
    thinking, tier: not taken.
    cache=True: Chat completions: a cache point on the last turn, which is how OpenRouter caches
                Anthropic and Gemini models. OpenAI models cache by themselves. Responses: a
                `prompt_cache_key`.
    Turn.cache: Chat completions only: a cache point on that turn.
    """
    catalog = "openrouter"
    example = "openai/gpt-6-luna"

    def __new__(cls, name="OpenRouter", url="https://openrouter.ai/api/v1/chat/completions", signin=None, *,
                protocol=Protocol.CHAT_COMPLETIONS, headers=None):
        if not issubclass(cls, (_Responses, _Chat)):
            cls = _two_protocols(cls, protocol)
        return super().__new__(cls)

    def __init__(self, name="OpenRouter", url="https://openrouter.ai/api/v1/chat/completions", signin=None, *,
                 protocol=Protocol.CHAT_COMPLETIONS, headers=None):
        super().__init__(name, url, signin or Key("openrouter"), headers=headers)
        self.turn_cache = self.protocol is Protocol.CHAT_COMPLETIONS
        if self.protocol is Protocol.CHAT_COMPLETIONS:
            self.effort_style, self.cache_style = "reasoning", "blocks"


_MIXES = {}


def _two_protocols(base, protocol):
    """The class for an endpoint that exists in two protocols, such as OpenAIEndpoint."""
    try:
        protocol = Protocol(protocol)
        mixin = {Protocol.RESPONSES: _Responses, Protocol.CHAT_COMPLETIONS: _Chat}[protocol]
    except (ValueError, KeyError):
        raise ValueError(f"{base.__name__} speaks Protocol.RESPONSES or Protocol.CHAT_COMPLETIONS.") from None
    if (base, protocol) not in _MIXES:
        _MIXES[base, protocol] = type(base.__name__, (mixin, base), {"__doc__": base.__doc__, "__module__": base.__module__})
    return _MIXES[base, protocol]


# ---- Decision endpoints -----------------------------------------------------------------------


class DecisionEndpoint(_Destination, ABC):
    """An address that answers questions about a text with probabilities, not with text.

    It has no `send`, takes no Conversation and has no effort or tier. Use it through
    `gruve.post.judges`, or call `scores()` here. It is never a place to send a conversation.
    """
    protocol = Protocol.DECISIONS

    @abstractmethod
    def payload(self, questions: dict, text: str, *, model: str, body: dict | None = None) -> dict:
        """Exactly the JSON that `scores()` would post, for yes-or-no questions by name."""

    @abstractmethod
    def read(self, raw: dict, questions: dict) -> dict:
        """The probability of yes for each question's name, from the provider's JSON."""

    async def scores(self, questions: dict, text: str, *, model: str, headers: dict | None = None,
                     body: dict | None = None) -> dict:
        """Ask named yes-or-no questions about one text. Returns {name: probability of yes}.

        Every probability is between 0 and 1. The questions are answered independently, so the
        numbers need not add up to one.
        """
        if not isinstance(text, str):
            raise TypeError("The text to judge comes last and is a string. For a Transcript pass said.text.")
        if not isinstance(questions, dict) or not questions or not all(
                isinstance(k, str) and k and isinstance(v, str) and v.strip() for k, v in questions.items()):
            raise Unsupported(f'{self.name}: questions are a dictionary of name to question, such as '
                              '{"roleplay": "Is this roleplay?"}.')
        if not isinstance(model, str) or not model.strip():
            raise Unsupported(f"{self.name}: model= is the decision model's name, for example model={self.example!r}.")
        raw = await self.post(self.payload(questions, text, model=model, body=body), headers=headers)
        try:
            result = self.read(raw, questions)
            if result.keys() != questions.keys() or not all(
                    type(p) in (int, float) and isfinite(p) and 0 <= p <= 1 for p in result.values()):
                raise ValueError
        except (KeyError, TypeError, ValueError, AttributeError):
            raise Unreachable(f"{self.name} did not return one probability for each question.") from None
        return {name: float(result[name]) for name in questions}

    def _merge(self, made, body):
        for key, value in (body or {}).items():
            if value is None:
                made.pop(key, None)
            else:
                made[key] = value
        return made


class OpenAIDecisions(DecisionEndpoint):
    """OpenAI's Decisions API, paid by your OpenAI API key. Questions are sent as predicates."""
    example = "gpt-6-luna"

    def __init__(self, name="OpenAI Decisions", url="https://api.openai.com/v1/decisions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openai"), headers=headers)

    def payload(self, questions, text, *, model, body=None):
        return self._merge({"model": model, "input": text, "questions": [
            {"type": "predicate", "name": name, "instructions": question} for name, question in questions.items()]}, body)

    def read(self, raw, questions):
        answers = raw["answers"]
        if any(answer["type"] != "predicate" for answer in answers) or len(answers) != len(questions):
            raise ValueError
        return {answer["name"]: answer["probability"] for answer in answers}


class OpenRouterDecisions(DecisionEndpoint):
    """OpenRouter's Decisions API, paid by your OpenRouter API key. This is where Jev answers."""
    example = "typesafe/jev-1.16"

    def __init__(self, name="OpenRouter Decisions", url="https://openrouter.ai/api/v1/decisions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openrouter"), headers=headers)

    def payload(self, questions, text, *, model, body=None):
        return self._merge({"model": model, "state": text, "questions": {
            name: {"type": "noul", "instructions": question} for name, question in questions.items()}}, body)

    def read(self, raw, questions):
        answers = raw["answers"]
        if any(answer["type"] != "noul" for answer in answers.values()):
            raise ValueError
        return {name: answer["noul"] for name, answer in answers.items()}


# ---- The endpoints GRUVE knows ----------------------------------------------------------------

ANTHROPIC_MESSAGES = AnthropicEndpoint()
"""api.anthropic.com/v1/messages. Messages protocol. Your Anthropic API key."""

OPENAI_RESPONSES = OpenAIEndpoint()
"""api.openai.com/v1/responses. Responses protocol. Your OpenAI API key."""

OPENAI_COMPLETIONS = OpenAIEndpoint("OpenAI API (chat)", "https://api.openai.com/v1/chat/completions",
                             protocol=Protocol.CHAT_COMPLETIONS)
"""api.openai.com/v1/chat/completions. Chat completions protocol. Your OpenAI API key."""

CODEX_RESPONSES = CodexEndpoint()
"""chatgpt.com/backend-api/codex/responses. Responses protocol. Your ChatGPT subscription."""

OPENROUTER_COMPLETIONS = OpenRouterEndpoint()
"""openrouter.ai/api/v1/chat/completions. Chat completions protocol. Your OpenRouter API key."""

OPENROUTER_RESPONSES = OpenRouterEndpoint("OpenRouter (responses)", "https://openrouter.ai/api/v1/responses",
                                          protocol=Protocol.RESPONSES)
"""openrouter.ai/api/v1/responses. Responses protocol. Your OpenRouter API key."""

OPENAI_DECISIONS = OpenAIDecisions()
"""api.openai.com/v1/decisions. Decisions protocol. For `judges`, never for a conversation."""

OPENROUTER_DECISIONS = OpenRouterDecisions()
"""openrouter.ai/api/v1/decisions. Decisions protocol. For `judges`, never for a conversation."""

TEXT = (ANTHROPIC_MESSAGES, OPENAI_RESPONSES, OPENAI_COMPLETIONS, CODEX_RESPONSES, OPENROUTER_COMPLETIONS, OPENROUTER_RESPONSES)
"""Every text endpoint above, for a list or a loop."""

DECISIONS = (OPENAI_DECISIONS, OPENROUTER_DECISIONS)
"""Every decision endpoint above. Never mixed with TEXT."""
