"""Endpoints: where a request goes, which protocol it speaks and which sign-in pays for it.

    from gruve.post import Conversation, Effort, endpoints

    chat = Conversation(system="Fix the spelling. Return only the text.")
    chat.append_user("teh cat")
    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", effort=Effort.LOW)

The name of a constant is the provider and the protocol. `print(endpoints.ANTHROPIC_MESSAGES)` says
where it goes and who pays. Every endpoint takes the same Conversation. Each has its own settings,
and its `send` lists exactly those, so the editor completes them and marks one that does not belong.

`send` is `request` and then `Request.send`. Stop after `request` to see what would go out:

    request = endpoints.ANTHROPIC_MESSAGES.request(chat, model="claude-opus-5-5")
    print(request)                       # the address, the sign-in by name, the headers and the JSON
    request.body["speed"] = "fast"       # change anything
    reply = await request.send()         # or: raw = await request.send_raw()

For a server of your own, call a protocol class with its address:

    LOCAL = CompletionsEndpoint("LOCAL", "http://localhost:8080/v1/chat/completions")
"""
from __future__ import annotations

from abc import ABC, abstractmethod
from collections.abc import Mapping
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
from typing import Any, Literal, Required, TypedDict, Unpack, get_args, get_origin, get_type_hints

from .conversation import Conversation, Role, Turn

MAX_REPLY = 32 * 1024 * 1024
SECONDS = 60


class Protocol(str, Enum):
    """The shape of the JSON an endpoint takes. An endpoint has exactly one."""
    MESSAGES = "Messages"
    RESPONSES = "Responses"
    CHAT_COMPLETIONS = "Chat Completions"
    DECISIONS = "Decisions"


class Effort(str, Enum):
    """How hard the model reasons. Not every endpoint and model takes every level. `check()` knows."""
    NONE = "none"
    MINIMAL = "minimal"
    LOW = "low"
    MEDIUM = "medium"
    HIGH = "high"
    XHIGH = "xhigh"
    MAX = "max"


class Thinking(str, Enum):
    """Anthropic's thinking switch. Leave it out and the model follows its own default."""
    ADAPTIVE = "adaptive"
    DISABLED = "disabled"


class Speed(str, Enum):
    """Anthropic's fast mode. FAST answers sooner and costs more. Only some models have it."""
    STANDARD = "standard"
    FAST = "fast"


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


# ---- Settings: what each endpoint's send() takes ----------------------------------------------
#
# One class per endpoint. The editor reads them, so it completes the settings of the endpoint you
# wrote and marks one that does not belong. check() reads the same classes before a request.
# A setting you leave out is not sent.


class Settings(TypedDict, total=False):
    """What every text endpoint takes."""
    model: Required[str]            # The model's name as this provider writes it.
    cache: bool                     # Ask the provider to reuse the unchanged start of the request.
    timeout: float                  # Seconds until the whole answer must be there. Left out, 60.
    headers: Mapping[str, str]      # Extra HTTP headers. They win over GRUVE's.
    body: Mapping[str, Any]         # Fields of the JSON in the provider's own words. They win. None removes one.


_GPT_EFFORT = Literal[Effort.NONE, Effort.MINIMAL, Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH]
_CLAUDE_EFFORT = Literal[Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH, Effort.MAX]
_OPENAI_TIER = Literal[Tier.AUTO, Tier.DEFAULT, Tier.FLEX, Tier.PRIORITY, Tier.SCALE, Tier.FAST]


class MessagesSettings(Settings, total=False):
    """Any server that speaks Messages."""
    effort: _CLAUDE_EFFORT
    thinking: Thinking
    tier: Literal[Tier.AUTO, Tier.STANDARD_ONLY]
    speed: Speed
    max_tokens: int                 # Thinking counts too. Left out, 16000, because Messages insists on a number.


class AnthropicMessagesSettings(MessagesSettings, total=False):
    """ANTHROPIC_MESSAGES."""


class ResponsesSettings(Settings, total=False):
    """Any server that speaks Responses."""
    effort: Effort
    tier: Tier
    max_tokens: int
    store: bool                     # Let the provider keep this answer, so a later request can continue from it.
    previous: str                   # The id of a stored answer. The conversation then holds only what is new.


class OpenAIResponsesSettings(Settings, total=False):
    """OPENAI_RESPONSES."""
    effort: _GPT_EFFORT
    tier: _OPENAI_TIER
    max_tokens: int
    store: bool
    previous: str


class CodexResponsesSettings(Settings, total=False):
    """CODEX_RESPONSES. It never stores, and has two tiers of its own."""
    effort: _GPT_EFFORT
    tier: Literal[Tier.PRIORITY, Tier.ULTRAFAST]
    max_tokens: int


class OpenRouterResponsesSettings(Settings, total=False):
    """OPENROUTER_RESPONSES."""
    effort: Effort
    max_tokens: int


class CompletionsSettings(Settings, total=False):
    """Any server that speaks Chat Completions."""
    effort: Effort
    tier: Tier
    max_tokens: int


class OpenAICompletionsSettings(Settings, total=False):
    """OPENAI_COMPLETIONS."""
    effort: _GPT_EFFORT
    tier: _OPENAI_TIER
    max_tokens: int


class OpenRouterCompletionsSettings(Settings, total=False):
    """OPENROUTER_COMPLETIONS."""
    effort: Effort
    max_tokens: int


class XaiCompletionsSettings(Settings, total=False):
    """XAI_COMPLETIONS."""
    max_tokens: int


class DecisionSettings(TypedDict, total=False):
    """What a decision endpoint takes."""
    model: Required[str]
    timeout: float
    headers: Mapping[str, str]
    body: Mapping[str, Any]


_ENUMS = {"effort": Effort, "thinking": Thinking, "tier": Tier, "speed": Speed}


def _hints(kind):
    return get_type_hints(kind)


def _members(hint):
    """The enum members an annotation allows: all of an Enum, or those a Literal names."""
    if isinstance(hint, type) and issubclass(hint, Enum):
        return tuple(hint)
    return tuple(get_args(hint)) if get_origin(hint) is Literal else ()


def _choice(kind, value, setting):
    """A setting as its enum. A wrong word is named with the words that exist."""
    if isinstance(value, kind):
        return value
    try:
        return kind(value)
    except ValueError:
        # "HIGH" for Effort.HIGH is what the tables print, so it means the same.
        if isinstance(value, str) and value.upper() in kind.__members__:
            return kind[value.upper()]
        names = ", ".join(f"{kind.__name__}.{item.name}" for item in kind)
        raise Unsupported(f"{setting}={value!r} is not a value of {kind.__name__}. Choose one of {names}.") from None


def _join(words, last="or"):
    return f" {last} ".join(filter(None, (", ".join(words[:-1]), words[-1])))


def _names(items):
    return _join([f"{type(item).__name__}.{item.name}" for item in items])


# ---- What goes out and what comes back --------------------------------------------------------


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
    request:  the Request that was sent.
    endpoint: the endpoint that answered.
    model:    the model the provider says it used.
    seconds:  how long the request took.
    """
    text: str
    id: str | None
    usage: Usage
    raw: dict = field(repr=False)
    request: "Request" = field(repr=False)
    model: str = ""
    seconds: float = 0.0

    @property
    def endpoint(self) -> "Endpoint":
        return self.request.endpoint

    @property
    def turn(self) -> Turn:
        return Turn(Role.ASSISTANT, self.text, meta={"model": self.model, "id": self.id, "endpoint": self.endpoint.name})


@dataclass
class Request:
    """One HTTP request that has not been sent. Print it to read it. Change anything in it.

    endpoint: where it goes. `url` is its address.
    body:     the JSON, as a dictionary.
    headers:  the HTTP headers, without the sign-in. The sign-in is added while sending, so the
              secret is never in this object and never printed. An `authorization` or `x-api-key`
              header of your own is sent instead of the sign-in.
    timeout:  seconds until the whole answer must be there.

    `endpoint.request(chat, model=...)` builds one from a conversation. You can also write one by
    hand: Request(endpoints.ANTHROPIC_MESSAGES, {"model": ..., "messages": [...]}). Nothing in a
    request is checked when it is sent. What you see is what goes out.
    """
    endpoint: "_Destination"
    body: dict
    headers: dict = field(default_factory=dict)
    timeout: float = SECONDS

    def __post_init__(self):
        if not isinstance(self.body, dict):
            raise TypeError("A Request takes its body as a dictionary.")
        self.headers = {**self.endpoint.headers, **self.headers}

    @property
    def url(self) -> str:
        return self.endpoint.url

    def __str__(self):
        lines = [f"POST {self.url}", f"sign-in: {self.endpoint.signin}",
                 *(f"{name}: {value}" for name, value in self.headers.items())]
        return "\n".join([*lines, "", json.dumps(self.body, ensure_ascii=False, indent=2)])

    async def send_raw(self) -> dict:
        """Send it and return the provider's JSON as it is.

        A streamed Responses answer ("stream": true) comes back as its finished response object.
        Raises Refused when the provider says no.
        """
        endpoint, body = self.endpoint, self.body
        own = {name.lower() for name in self.headers} & {"authorization", "x-api-key"}
        for attempt in (0, 1):
            signed = {} if own else await asyncio.to_thread(endpoint.signin.headers, fresh=bool(attempt))
            sent = {**signed, **self.headers}
            if body.get("stream"):
                sent.setdefault("accept", "text/event-stream")
            status, kind, raw = await _exchange(self.url, sent, body, self.timeout)
            # A remembered token can be stale. Ask its program once more before giving up.
            if status != 401 or attempt or own or not getattr(endpoint.signin, "cache", False):
                break
        if status != 200:
            raise Refused(endpoint.name, status, _reason(raw))
        try:
            if "text/event-stream" in kind or body.get("stream"):
                if endpoint.protocol is not Protocol.RESPONSES:
                    raise Unreachable(f"{endpoint.name}: GRUVE reads a streamed answer only for Responses. "
                                      'Leave "stream" out of the body.')
                return _streamed_response(endpoint.name, raw)
            reply = json.loads(raw)
            if not isinstance(reply, dict):
                raise ValueError
            return reply
        except (ValueError, KeyError, TypeError):
            raise Unreachable(f"{endpoint.name} sent a reply that is not the JSON this protocol uses.") from None

    async def send(self) -> Reply:
        """Send it and return the model's Reply. Raises Incomplete when the answer is not a finished text."""
        endpoint = self.endpoint
        if not isinstance(endpoint, Endpoint):
            raise TypeError(f"{endpoint.name} answers with probabilities, not with text. Use send_raw(), or gruve.post.judges.")
        started = monotonic()
        raw = await self.send_raw()
        try:
            text, usage = endpoint._parse(raw)
        except (KeyError, TypeError, IndexError, AttributeError):
            raise Unreachable(f"{endpoint.name} sent a reply that is not the JSON this protocol uses.") from None
        if not isinstance(text, str) or not text.strip() or "\x00" in text:
            raise Incomplete(f"{endpoint.name}: the answer has no text.")
        ident, model = raw.get("id"), raw.get("model")
        return Reply(text, ident if isinstance(ident, str) else None, usage, raw, self,
                     model if isinstance(model, str) else "", monotonic() - started)


# ---- The one place that touches the network ---------------------------------------------------


async def _exchange(url: str, headers: dict, body: dict, seconds: float = SECONDS) -> tuple[int, str, bytes]:
    """POST JSON and return the status, the content type and the body. Tests replace this."""
    import httpx
    from . import neoproxy
    data = bytearray()
    try:
        # A longer wait than usual was asked for on purpose, so no part of it is cut short.
        each = seconds if seconds > SECONDS else max(seconds - 5, 1)
        async with asyncio.timeout(seconds), httpx.AsyncClient(trust_env=False, timeout=each,
                                                               verify=neoproxy.trust(url)) as client:
            async with client.stream("POST", url, headers=headers, json=body) as reply:
                async for chunk in reply.aiter_bytes():
                    if len(data) + len(chunk) > MAX_REPLY:
                        raise Unreachable("The provider's reply was too large to read.")
                    data.extend(chunk)
                return reply.status_code, reply.headers.get("content-type", ""), bytes(data)
    except (OSError, TimeoutError, httpx.HTTPError):
        raise Unreachable(f"No answer from {url.split('/')[2]} within {seconds:g} seconds.") from None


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
            final = event.get("response") or {}
            reason = _reason(json.dumps(event)) or _reason(json.dumps(final))
            if ((final.get("incomplete_details") or {}).get("reason")) == "max_output_tokens":
                raise Incomplete(f"{name}: the answer stopped early (max_output_tokens). Raise max_tokens=.")
            raise Incomplete(f"{name}: the stream ended with {kind or 'an error'}." + (f" It said: {reason}" if reason else ""))
        elif kind == "response.completed":
            final = event["response"]
            if not any(item.get("type") == "message" for item in final.get("output") or ()) and parts:
                # Some servers leave the finished text out of the last event. The pieces have it.
                final["output"] = [{"type": "message", "role": "assistant", "status": "completed",
                                    "content": [{"type": "output_text", "text": "".join(parts)}]}]
            return final
    raise Incomplete(f"{name}: the stream ended before the answer was complete.")


def _merge(made, body):
    """Her own fields win. None removes one."""
    for key, value in (body or {}).items():
        if value is None:
            made.pop(key, None)
        else:
            made[key] = value
    return made


class _Destination:
    """What text endpoints and decision endpoints share: a name, an address, a protocol and a sign-in."""
    protocol: Protocol
    Settings: type = Settings
    example: str = "the-model-name"

    def __init__(self, name: str, url: str, signin: SignIn | None = None, *, headers: Mapping[str, str] | None = None):
        if not url.startswith(("https://", "http://")):
            raise ValueError("An endpoint's url is the full address, starting with https://")
        self.name, self.url, self.signin = name, url, signin or Anonymous()
        self.headers = dict(headers or {})

    def __str__(self):
        return f"{self.name}: POST {self.url} · {self.protocol.value} protocol · paid by {self.signin}"

    def __repr__(self):
        return f"<{type(self).__name__} {self}>"

    def takes(self, setting: str) -> tuple:
        """The values this endpoint takes for effort, thinking, tier or speed. Empty when it has no such setting."""
        return _members(_hints(self.Settings).get(setting))

    def _unknown(self, key):
        shared = _hints(Settings)
        mine = [name for name in _hints(self.Settings) if name not in shared] + [name for name in shared if name != "model"]
        hint = " Use effort= for reasoning." if key == "thinking" and "effort" in mine else ""
        field_name = self._fields.get(key)
        escape = (f'To send the provider\'s own field anyway, use body={{"{field_name}": ...}}.' if isinstance(field_name, str)
                  else "To send a field in the provider's own words, use body={...}.")
        return Unsupported(f"{self.name} does not take {key}=. Leave it out.{hint} It takes model, {_join(mine, 'and')}. {escape}")

    _fields: dict = {}   # A setting's name in this protocol's JSON, for the sentence above.

    def _basics(self, settings):
        """The checks every endpoint shares. Returns the settings without those left as None."""
        settings = {key: value for key, value in settings.items() if value is not None}
        hints = _hints(self.Settings)
        for key in settings:
            if key not in hints:
                raise self._unknown(key)
        model = settings.get("model")
        if not isinstance(model, str) or not model.strip():
            raise Unsupported(f"{self.name}: model= is the model's name as the provider writes it, for example "
                              f"model={self.example!r}.")
        timeout = settings.get("timeout", SECONDS)
        if type(timeout) not in (int, float) or not 0 < timeout <= 600:
            raise Unsupported(f"{self.name}: timeout= is a number of seconds, at most 600.")
        for key in ("headers", "body"):
            if not isinstance(settings.get(key, {}), Mapping):
                raise Unsupported(f"{self.name}: {key}= is a dictionary.")
        return settings


# ---- Text endpoints ---------------------------------------------------------------------------

_BLOCK = {"type": "ephemeral"}


class Endpoint(_Destination, ABC):
    """One address that turns a Conversation into text.

    name:     what errors and `print` call it. For GRUVE's own it is the constant's name.
    url:      the full address every request is posted to.
    signin:   who pays: a Key, a TokenCommand or Anonymous.
    protocol: which JSON it speaks. It belongs to the class, so you never pass it.

    Do not call this class. Call a protocol class (MessagesEndpoint, ResponsesEndpoint,
    CompletionsEndpoint) for a server of your own, or use a constant.

    What a subclass states about itself:
    Settings:     the class that lists what `send` takes. `check()` reads it too.
    system_turns: False when the server refuses a system turn in the middle. Then it is added
                  to the system prompt and one line says so.
    turn_cache:   False when `Turn.cache` cannot be sent. Then it is left out and one line says so.
    catalog:      the provider's name in the saved model list, when it has one.
    """
    system_turns: bool = True
    turn_cache: bool = True
    catalog: str = ""

    def check(self, **settings: Unpack[Settings]) -> None:
        """Raise Unsupported when this endpoint or this model does not take a setting.

        `request()` and `send()` call this first, so a wrong setting never costs a request. It uses
        this endpoint's Settings class and, when the saved model list knows the model, what the
        provider reports for it. A model the list does not know is never refused here.
        """
        self._checked(settings)

    def _checked(self, settings):
        settings = self._basics(settings)
        hints, model = _hints(self.Settings), settings["model"]
        known = self._known(model)
        for key, kind in _ENUMS.items():
            if key not in settings:
                continue
            value = settings[key] = _choice(kind, settings[key], key)
            allowed = _members(hints[key])
            escape = self._escape(key, value)
            if value not in allowed:
                raise Unsupported(f"{self.name} does not take {key}={kind.__name__}.{value.name}. "
                                  f"It takes {_names(allowed)}.{escape}")
            listed = getattr(known, {"effort": "efforts", "thinking": "thinking"}.get(key, ""), None)
            if listed is not None and value.value not in listed:
                usable = [item for item in allowed if item.value in listed]
                takes = f"does not take {key}={kind.__name__}.{value.name}. It takes {_names(usable)}." if usable else \
                    f"takes no {key} setting. Leave {key}= out."
                raise Unsupported(f"{self.name}: {model} {takes} That is what the saved model list says.{escape}")
        if "max_tokens" in settings and (type(settings["max_tokens"]) is not int or settings["max_tokens"] < 1):
            raise Unsupported(f"{self.name}: max_tokens= is a whole number above zero, or left out.")
        for key in ("cache", "store"):
            if type(settings.get(key, False)) is not bool:
                raise Unsupported(f"{self.name}: {key}= is True or False.")
        if "previous" in settings:
            if not isinstance(settings["previous"], str):
                raise Unsupported(f"{self.name}: previous= is the id of an earlier reply, as text.")
            if not settings.get("store"):
                raise Unsupported(f"{self.name}: previous= continues a stored conversation, so pass store=True with it, "
                                  "as on the request that returned that id.")
        return settings

    def _escape(self, key, value):
        """How to send a value anyway. A setting that is one plain field gets the exact words."""
        name = self._fields.get(key)
        if isinstance(name, str) and key in ("tier", "speed"):
            return f' To send it anyway, use body={{"{name}": "{value.value}"}}.'
        return " To send it anyway, write the provider's own field in body={...}."

    def _known(self, model):
        if not self.catalog:
            return None
        try:
            from . import catalog
            return catalog.find(self.catalog, model)
        except Exception:  # The saved list is a convenience. Without it nothing is ruled out.
            return None

    def request(self, conversation: Conversation, **settings: Unpack[Settings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[Settings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed.

        A setting you leave out is not sent. One this endpoint or model does not take raises
        Unsupported before the request. A request the provider turns down raises Refused.
        """
        return await self._request(conversation, settings).send()

    def _request(self, conversation, settings):
        if not isinstance(conversation, Conversation):
            raise TypeError("Pass a Conversation. Build one with Conversation(system=...) and append_user(...).")
        settings = self._checked(settings)
        system, turns = conversation.system, list(conversation.turns)
        if not turns and not settings.get("previous"):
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
        get = settings.get
        made = self._build(system, turns, model=settings["model"], effort=get("effort"), thinking=get("thinking"),
                           tier=get("tier"), speed=get("speed"), cache=get("cache", False), max_tokens=get("max_tokens"),
                           store=get("store", False), previous=get("previous"))
        return Request(self, _merge(made, get("body")), dict(get("headers") or {}), get("timeout", SECONDS))

    @abstractmethod
    def _build(self, system, turns, *, model, effort, thinking, tier, speed, cache, max_tokens, store, previous) -> dict:
        """The protocol's JSON for checked settings."""

    @abstractmethod
    def _parse(self, raw: dict) -> tuple[str, Usage]:
        """The finished text and the token counts of the protocol's reply, or Incomplete."""


def _say(line):
    """One warning line on the console. A run goes on."""
    print("gruve.post: " + line, file=sys.stderr)


def _count(value):
    return value if type(value) is int and value >= 0 else 0


def _cache_key(model, system):
    """The same model and system prompt give the same key, so repeated requests reach the same cache."""
    return "gruve-" + hashlib.sha256(f"{model}\0{system or ''}".encode()).hexdigest()[:24]


class MessagesEndpoint(Endpoint):
    """A server that speaks Anthropic's Messages protocol. The system prompt is the `system` field.

    effort:     `output_config.effort`.
    thinking:   `thinking.type`.
    tier:       `service_tier`.
    speed:      `speed`.
    cache=True: one automatic cache point at the end of the request (`cache_control`).
    Turn.cache: a cache point on that turn. Anthropic takes at most four.
    max_tokens: Messages requires it. Left out, GRUVE sends 16000.
    A system turn in the middle is sent where it stands. It has to follow a user turn.
    """
    protocol = Protocol.MESSAGES
    Settings = MessagesSettings
    _fields = {"tier": "service_tier", "speed": "speed", "max_tokens": "max_tokens"}

    def request(self, conversation: Conversation, **settings: Unpack[MessagesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[MessagesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()

    def _build(self, system, turns, *, model, effort, thinking, tier, speed, cache, max_tokens, store, previous):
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
        if speed:
            body["speed"] = speed.value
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


class ResponsesEndpoint(Endpoint):
    """A server that speaks OpenAI's Responses protocol. The system prompt is `instructions`.

    effort:     `reasoning.effort`.
    tier:       `service_tier`.
    cache=True: a `prompt_cache_key` made from the model and the system prompt, so repeated
                requests reach the same cache.
    Turn.cache: an explicit cache point on that turn.
    max_tokens: `max_output_tokens`.
    store, previous: store=True keeps the answer at the provider, and previous=reply.id continues
                from it. Left out, nothing is stored.
    """
    protocol = Protocol.RESPONSES
    Settings = ResponsesSettings
    stream = False        # The Codex endpoint answers only as a stream.
    _fields = {"tier": "service_tier", "max_tokens": "max_output_tokens", "store": "store",
               "previous": "previous_response_id"}

    def request(self, conversation: Conversation, **settings: Unpack[ResponsesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[ResponsesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()

    def _build(self, system, turns, *, model, effort, thinking, tier, speed, cache, max_tokens, store, previous):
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


class CompletionsEndpoint(Endpoint):
    """A server that speaks Chat Completions, which most other servers do. The system prompt is the first message.

    effort:     `reasoning_effort`.
    tier:       `service_tier`.
    cache=True: a `prompt_cache_key`, as with Responses.
    Turn.cache: not available. The mark is left out and one line says so.
    max_tokens: `max_completion_tokens`.

    For a server of your own: CompletionsEndpoint("LOCAL", "http://localhost:8080/v1/chat/completions")
    """
    protocol = Protocol.CHAT_COMPLETIONS
    Settings = CompletionsSettings
    turn_cache = False
    effort_style = "reasoning_effort"   # OpenRouter writes {"reasoning": {"effort": ...}}.
    cache_style = "key"                 # OpenRouter marks the content, as Anthropic does.
    limit = "max_completion_tokens"
    _fields = {"tier": "service_tier", "max_tokens": "max_completion_tokens"}

    def request(self, conversation: Conversation, **settings: Unpack[CompletionsSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[CompletionsSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()

    def _build(self, system, turns, *, model, effort, thinking, tier, speed, cache, max_tokens, store, previous):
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
            body[self.limit] = max_tokens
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


class AnthropicMessages(MessagesEndpoint):
    """Anthropic's API with the Messages protocol, paid by your Anthropic API key.

    effort:   LOW, MEDIUM, HIGH, XHIGH or MAX. Older models take none.
    thinking: ADAPTIVE or DISABLED. Many current models refuse DISABLED. Leave it out and lower the effort.
    tier:     AUTO or STANDARD_ONLY.
    speed:    FAST on the models that have fast mode.
    The rest is as MessagesEndpoint says.
    """
    Settings = AnthropicMessagesSettings
    catalog = "anthropic"
    example = "claude-haiku-5-5"

    def __init__(self, name="ANTHROPIC_MESSAGES", url="https://api.anthropic.com/v1/messages", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("anthropic", header="x-api-key"),
                         headers={"anthropic-version": "2023-06-01", **(headers or {})})

    def request(self, conversation: Conversation, **settings: Unpack[AnthropicMessagesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[AnthropicMessagesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class OpenAIResponses(ResponsesEndpoint):
    """OpenAI's API with the Responses protocol, paid by your OpenAI API key.

    effort: NONE to XHIGH.
    tier:   AUTO, DEFAULT, FLEX, PRIORITY, SCALE or FAST.
    The rest is as ResponsesEndpoint says.
    """
    Settings = OpenAIResponsesSettings
    catalog = "openai"
    example = "gpt-6-luna"

    def __init__(self, name="OPENAI_RESPONSES", url="https://api.openai.com/v1/responses", signin=None, *, headers=None):
        super().__init__(name, url, signin or Key("openai"), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[OpenAIResponsesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[OpenAIResponsesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class OpenAICompletions(CompletionsEndpoint):
    """OpenAI's API with the older Chat Completions protocol, paid by your OpenAI API key.

    effort: NONE to XHIGH.
    tier:   AUTO, DEFAULT, FLEX, PRIORITY, SCALE or FAST.
    The rest is as CompletionsEndpoint says.
    """
    Settings = OpenAICompletionsSettings
    catalog = "openai"
    example = "gpt-6-luna"

    def __init__(self, name="OPENAI_COMPLETIONS", url="https://api.openai.com/v1/chat/completions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openai"), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[OpenAICompletionsSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[OpenAICompletionsSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class CodexResponses(ResponsesEndpoint):
    """The address Codex uses, with the Responses protocol. Your ChatGPT subscription pays, not an API key.

    GRUVE has no sign-in of its own for it: the token comes from a program, by default
    `npi token openai-codex`. Pass another TokenCommand as signin= when a different tool owns it.

    effort:     NONE to XHIGH.
    tier:       PRIORITY or ULTRAFAST. It refuses FLEX and FAST.
    cache=True: a `prompt_cache_key`, as on the OpenAI API.
    Turn.cache: not available. The mark is left out and one line says so.
    It takes no store or previous. It never stores, so send the turns each time.
    It answers only as a stream. GRUVE reads the stream to its end for you.
    """
    Settings = CodexResponsesSettings
    stream = True
    turn_cache = False
    example = "gpt-6-luna"

    def __init__(self, name="CODEX_RESPONSES", url="https://chatgpt.com/backend-api/codex/responses", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or TokenCommand(("npi", "token", "openai-codex"),
                                                          "the ChatGPT subscription (npi token openai-codex)",
                                                          cache=True), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[CodexResponsesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[CodexResponsesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class NeoProxy(CompletionsEndpoint):
    """NeoProxy on this computer with the Chat Completions protocol, paid by whatever it is signed in to.

    Model names are the ones NeoProxy lists: "neoproxy/claude/claude-haiku-5-5".
    Where it is, and its certificate, are said in `neoproxy.py`.

    effort:     `reasoning_effort`. NeoProxy translates it for the model.
    tier:       `service_tier`. Whether the provider honors it cannot be read from the reply.
    max_tokens: `max_completion_tokens`.
    """
    catalog = "neoproxy"
    example = "neoproxy/claude/claude-haiku-5-5"

    def __init__(self, name="NEOPROXY", url=None, signin=None, *, headers=None):
        from . import neoproxy
        super().__init__(name, url or neoproxy.place().url + "/chat/completions", signin or Key("neoproxy"), headers=headers)


class OpenRouterCompletions(CompletionsEndpoint):
    """OpenRouter with the Chat Completions protocol, paid by your OpenRouter API key.

    Model names carry the maker: "openai/gpt-6-luna".

    effort:     any Effort, as `reasoning.effort`. OpenRouter maps it for the model.
    cache=True: a cache point on the last turn, which is how OpenRouter caches Anthropic and
                Gemini models. OpenAI models cache by themselves.
    Turn.cache: a cache point on that turn.
    max_tokens: `max_tokens`.
    It takes no thinking and no tier.
    """
    Settings = OpenRouterCompletionsSettings
    turn_cache = True
    effort_style, cache_style, limit = "reasoning", "blocks", "max_tokens"
    catalog = "openrouter"
    example = "openai/gpt-6-luna"
    _fields = {"max_tokens": "max_tokens"}

    def __init__(self, name="OPENROUTER_COMPLETIONS", url="https://openrouter.ai/api/v1/chat/completions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openrouter"), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[OpenRouterCompletionsSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[OpenRouterCompletionsSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class XaiCompletions(CompletionsEndpoint):
    """xAI's API with the Chat Completions protocol, for Grok. Your xAI account pays.

    GRUVE's own xAI sign-in is not used here: the token comes from a program, by default
    `npi token xai-oauth`. Pass another TokenCommand as signin= when a different tool owns it.

    max_tokens: `max_completion_tokens`.
    cache=True: a `prompt_cache_key`.
    Turn.cache: not available. The mark is left out and one line says so.
    It takes no effort, thinking or tier. Pick a reasoning or a non-reasoning model by its name.
    """
    Settings = XaiCompletionsSettings
    example = "grok-4.20-0309-non-reasoning"
    _fields = {"max_tokens": "max_completion_tokens"}

    def __init__(self, name="XAI_COMPLETIONS", url="https://api.x.ai/v1/chat/completions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or TokenCommand(("npi", "token", "xai-oauth"), "the xAI sign-in that npi keeps",
                                                           cache=True), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[XaiCompletionsSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[XaiCompletionsSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


class OpenRouterResponses(ResponsesEndpoint):
    """OpenRouter with the Responses protocol, paid by your OpenRouter API key.

    effort:     any Effort. OpenRouter maps it for the model.
    cache=True: a `prompt_cache_key`.
    Turn.cache: not available. The mark is left out and one line says so.
    It takes no thinking, tier, store or previous.
    """
    Settings = OpenRouterResponsesSettings
    turn_cache = False
    catalog = "openrouter"
    example = "openai/gpt-6-luna"

    def __init__(self, name="OPENROUTER_RESPONSES", url="https://openrouter.ai/api/v1/responses", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openrouter"), headers=headers)

    def request(self, conversation: Conversation, **settings: Unpack[OpenRouterResponsesSettings]) -> Request:
        """Check the settings and build the Request without sending it. Print it to see it."""
        return self._request(conversation, settings)

    async def send(self, conversation: Conversation, **settings: Unpack[OpenRouterResponsesSettings]) -> Reply:
        """Send the conversation and return the model's Reply. The conversation is not changed."""
        return await self._request(conversation, settings).send()


# ---- Decision endpoints -----------------------------------------------------------------------


class DecisionEndpoint(_Destination, ABC):
    """An address that answers questions about a text with probabilities, not with text.

    It has no `send`, takes no Conversation and has no effort or tier. Use it through
    `gruve.post.judges`, or call `scores()` here. It is never a place to send a conversation.
    """
    protocol = Protocol.DECISIONS
    Settings = DecisionSettings

    @abstractmethod
    def _build(self, questions: dict, text: str, model: str) -> dict:
        """The provider's JSON for yes-or-no questions by name."""

    @abstractmethod
    def _parse(self, raw: dict, questions: dict) -> dict:
        """The probability of yes for each question's name, from the provider's JSON."""

    def check(self, **settings: Unpack[DecisionSettings]) -> None:
        """Raise Unsupported for a setting a decision endpoint does not take."""
        self._basics(settings)

    def request(self, questions: dict[str, str], text: str, **settings: Unpack[DecisionSettings]) -> Request:
        """Build the Request that `scores()` would send, without sending it. Print it to see it."""
        if not isinstance(text, str):
            raise TypeError("The text to judge comes last and is a string. For a Transcript pass said.text.")
        if not isinstance(questions, dict) or not questions or not all(
                isinstance(k, str) and k and isinstance(v, str) and v.strip() for k, v in questions.items()):
            raise Unsupported(f'{self.name}: questions are a dictionary of name to question, such as '
                              '{"roleplay": "Is this roleplay?"}.')
        settings = self._basics(settings)
        made = _merge(self._build(questions, text, settings["model"]), settings.get("body"))
        return Request(self, made, dict(settings.get("headers") or {}), settings.get("timeout", SECONDS))

    async def scores(self, questions: dict[str, str], text: str, **settings: Unpack[DecisionSettings]) -> dict[str, float]:
        """Ask named yes-or-no questions about one text. Returns {name: probability of yes}.

        Every probability is between 0 and 1. The questions are answered independently, so the
        numbers need not add up to one.
        """
        raw = await self.request(questions, text, **settings).send_raw()
        try:
            result = self._parse(raw, questions)
            if result.keys() != questions.keys() or not all(
                    type(p) in (int, float) and isfinite(p) and 0 <= p <= 1 for p in result.values()):
                raise ValueError
        except (KeyError, TypeError, ValueError, AttributeError):
            raise Unreachable(f"{self.name} did not return one probability for each question.") from None
        return {name: float(result[name]) for name in questions}


class OpenAIDecisions(DecisionEndpoint):
    """OpenAI's Decisions API, paid by your OpenAI API key. Questions are sent as predicates."""
    example = "gpt-6-luna"

    def __init__(self, name="OPENAI_DECISIONS", url="https://api.openai.com/v1/decisions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openai"), headers=headers)

    def _build(self, questions, text, model):
        return {"model": model, "input": text, "questions": [
            {"type": "predicate", "name": name, "instructions": question} for name, question in questions.items()]}

    def _parse(self, raw, questions):
        answers = raw["answers"]
        if any(answer["type"] != "predicate" for answer in answers) or len(answers) != len(questions):
            raise ValueError
        return {answer["name"]: answer["probability"] for answer in answers}


class OpenRouterDecisions(DecisionEndpoint):
    """OpenRouter's Decisions API, paid by your OpenRouter API key. This is where Jev answers."""
    example = "typesafe/jev-1.16"

    def __init__(self, name="OPENROUTER_DECISIONS", url="https://openrouter.ai/api/v1/decisions", signin=None, *,
                 headers=None):
        super().__init__(name, url, signin or Key("openrouter"), headers=headers)

    def _build(self, questions, text, model):
        return {"model": model, "state": text, "questions": {
            name: {"type": "noul", "instructions": question} for name, question in questions.items()}}

    def _parse(self, raw, questions):
        answers = raw["answers"]
        if any(answer["type"] != "noul" for answer in answers.values()):
            raise ValueError
        return {name: answer["noul"] for name, answer in answers.items()}


# ---- The endpoints GRUVE knows ----------------------------------------------------------------

ANTHROPIC_MESSAGES = AnthropicMessages()
"""api.anthropic.com/v1/messages. Messages protocol. Your Anthropic API key."""

OPENAI_RESPONSES = OpenAIResponses()
"""api.openai.com/v1/responses. Responses protocol. Your OpenAI API key."""

OPENAI_COMPLETIONS = OpenAICompletions()
"""api.openai.com/v1/chat/completions. Chat Completions protocol. Your OpenAI API key."""

CODEX_RESPONSES = CodexResponses()
"""chatgpt.com/backend-api/codex/responses. Responses protocol. Your ChatGPT subscription."""

OPENROUTER_COMPLETIONS = OpenRouterCompletions()
"""openrouter.ai/api/v1/chat/completions. Chat Completions protocol. Your OpenRouter API key."""

OPENROUTER_RESPONSES = OpenRouterResponses()
"""openrouter.ai/api/v1/responses. Responses protocol. Your OpenRouter API key."""

XAI_COMPLETIONS = XaiCompletions()
"""api.x.ai/v1/chat/completions. Chat Completions protocol. Your xAI account, through npi."""

NEOPROXY = NeoProxy()
"""NeoProxy on this computer. Chat Completions protocol. Your NeoProxy key."""

OPENAI_DECISIONS = OpenAIDecisions()
"""api.openai.com/v1/decisions. Decisions protocol. For `judges`, never for a conversation."""

OPENROUTER_DECISIONS = OpenRouterDecisions()
"""openrouter.ai/api/v1/decisions. Decisions protocol. For `judges`, never for a conversation."""

TEXT = (ANTHROPIC_MESSAGES, OPENAI_RESPONSES, OPENAI_COMPLETIONS, CODEX_RESPONSES, OPENROUTER_COMPLETIONS,
        OPENROUTER_RESPONSES, XAI_COMPLETIONS, NEOPROXY)
"""Every text endpoint above, for a list or a loop."""

DECISIONS = (OPENAI_DECISIONS, OPENROUTER_DECISIONS)
"""Every decision endpoint above. Never mixed with TEXT."""
