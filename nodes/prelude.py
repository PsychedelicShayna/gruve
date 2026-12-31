"""The built-in nodes. Each one is a short function, and its first line is what the editor draws."""
from __future__ import annotations

import asyncio
from enum import Enum
import json
from pathlib import Path
from typing import Any, TypeVar

from ..post import endpoints as _endpoints
from ..post.conversation import Conversation as _Conversation
from ..post.conversation import Turn as _Turn
from ..post.endpoints import Effort, Speed, Thinking, Tier
from .build import primitive
from .run import Paste as _Paste
from .run import here
from .spec import By, NodeProblem

A = TypeVar("A")
B = TypeVar("B")

Turns = list[dict[str, str]]


class Method(str, Enum):
    """How text gets into the window."""
    CHOSEN = "chosen for dictation"
    CTRL_V = "ctrl-v"
    CTRL_SHIFT_V = "ctrl-shift-v"
    TYPE = "type"


class Provider(str, Enum):
    ANTHROPIC = "ANTHROPIC_MESSAGES"
    OPENAI = "OPENAI_RESPONSES"
    OPENAI_CHAT = "OPENAI_COMPLETIONS"
    CODEX = "CODEX_RESPONSES"
    OPENROUTER = "OPENROUTER_COMPLETIONS"
    OPENROUTER_RESPONSES = "OPENROUTER_RESPONSES"
    XAI = "XAI_COMPLETIONS"


class Test(str, Enum):
    EQUALS = "is"
    CONTAINS = "contains"
    STARTS = "starts with"
    ENDS = "ends with"
    EMPTY = "is empty"
    LONGER = "is longer than"


CHOICES = [Method, Provider, Effort, Thinking, Tier, Speed, Test]


class Endpoint:
    """Where a request goes and with which settings. Made once, then used by any number of requests."""

    def __init__(self, provider, model, **settings):
        self.provider, self.model, self.settings = provider, model, settings


# Values --------------------------------------------------------------------------------------


@primitive("Values", "Text", noun="words", kinds={"value": "long"}, out="text")
def text(*, value: str = "") -> str:
    """A piece of text that is always the same."""
    return value


@primitive("Values", "Number", noun="amount", out="number")
def number(*, value: float = 0) -> float:
    """A number that is always the same."""
    return value


@primitive("Values", "Yes or no", noun="yes", out="answer")
def switch(*, value: bool = True) -> bool:
    """True or False, always the same."""
    return value


@primitive("Values", "List or dictionary", noun="constant", kinds={"value": "json", "type": "type"}, out="value")
def data(*, value: Any = None, type: str = "Any") -> By("type"):
    """A list, a dictionary or any other JSON value that is always the same."""
    return value


# Files ---------------------------------------------------------------------------------------


def _path(file):
    if not str(file).strip():
        raise NodeProblem("Give it a file name.")
    return here().folder / Path(file).expanduser()


@primitive("Files", "Load JSON", noun="loaded", kinds={"file": "file", "type": "type", "missing": "json"}, out="value",
           help={"file": "A name in the folder of this post-processor, or a complete path.",
                 "type": "What is in the file. The output wire carries this type.",
                 "missing": "What to send when there is no such file yet."})
def load_json(*, file: str = "conversation.json", type: str = "list[dict[str, str]]", missing: Any = []) -> By("type"):
    """Read a JSON file."""
    path = _path(file)
    if not path.exists():
        return missing
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as error:
        raise NodeProblem(f"{path.name} is not valid JSON. Line {error.lineno}: {error.msg}.") from None


@primitive("Files", "Save JSON", noun="saved", kinds={"file": "file"})
def save_json(value: list[Any] | dict[str, Any], *, file: str = "conversation.json", indent: int = 4, sort_keys: bool = False,
              ascii_only: bool = False) -> None:
    """Write a list or a dictionary to a JSON file. The file is replaced in one step."""
    try:
        made = json.dumps(value, indent=indent or None, sort_keys=sort_keys, ensure_ascii=ascii_only, allow_nan=False)
    except (TypeError, ValueError) as error:
        raise NodeProblem(f"This cannot be written as JSON. {error}.") from None
    _write(_path(file), made + "\n")


def _write(path, made):
    import os
    import tempfile
    path.parent.mkdir(parents=True, exist_ok=True)
    handle, name = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}.")
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as file:
            file.write(made)
        if path.exists():
            os.chmod(name, path.stat().st_mode & 0o777)
        os.replace(name, path)
    except BaseException:
        os.unlink(name)
        raise


# Conversation --------------------------------------------------------------------------------


@primitive("Conversation", "Append User", noun="asked", out="conversation")
def append_user(conversation: Turns, text: str) -> Turns:
    """The conversation with one more thing that you said."""
    return [*conversation, {"role": "user", "content": text}]


# Models --------------------------------------------------------------------------------------


@primitive("Models", "Endpoint", noun="provider", kinds={"model": "model"}, out="endpoint")
def endpoint(*, provider: Provider = Provider.ANTHROPIC, model: str = "claude-opus-5-6", reasoning: Effort | None = None,
             thinking: Thinking | None = None, tier: Tier | None = None, speed: Speed | None = None,
             max_tokens: int | None = None, cache: bool = False) -> Endpoint:
    """Which model answers, where it is, and how it is set."""
    settings = dict(effort=reasoning, thinking=thinking, tier=tier, speed=speed, max_tokens=max_tokens, cache=cache or None)
    settings = {key: value for key, value in settings.items() if value is not None}
    getattr(_endpoints, provider.value).check(model=model, **settings)
    return Endpoint(provider, model, **settings)


@primitive("Models", "Provider Request", noun="reply", out="turn")
async def request(endpoint: Endpoint, conversation: Turns, system: str | None = None) -> dict[str, str]:
    """Send the conversation and give back the assistant's turn."""
    said = _Conversation(system=system)
    said.turns = [_Turn(turn["role"], turn["content"]) for turn in conversation]
    answer = await getattr(_endpoints, endpoint.provider.value).send(said, model=endpoint.model, **endpoint.settings)
    return {"role": "assistant", "content": answer.text}


# Lists and dictionaries ----------------------------------------------------------------------


@primitive("Lists", "Append", noun="extended", count=1, out="items")
def append(items: list[A], *item: A) -> list[A]:
    """The list with these items added at the end, in the order of the inputs."""
    return [*items, *item]


@primitive("Dictionaries", "Get Field", noun="field", kinds={"type": "type"}, out="value")
def get_field(object: dict[str, Any], *, field: str = "content", type: str = "str") -> By("type"):
    """One field of a dictionary."""
    if field not in object:
        raise NodeProblem(f"There is no field {field!r}. It has {', '.join(map(str, object)) or 'none'}.")
    return object[field]


# Text ----------------------------------------------------------------------------------------


@primitive("Text", "Strip", noun="stripped", out="text")
def strip(text: str) -> str:
    """The text without spaces and empty lines around it."""
    return text.strip()


# Out -----------------------------------------------------------------------------------------


@primitive("Output", "Paste", noun="pasted")
def paste(content: str, *, method: Method = Method.CHOSEN) -> None:
    """Paste the text into the window that you dictated to."""
    here().pastes.append(_Paste(content, "" if method is Method.CHOSEN else method.value))
