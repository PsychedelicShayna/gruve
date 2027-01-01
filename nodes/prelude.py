"""The built-in nodes. Each one is a short function, and its first line is what the editor draws."""
from __future__ import annotations

import asyncio
from datetime import datetime
from enum import Enum
import json
import math
from pathlib import Path
import re
import shlex
from typing import Any, TypeVar

from ..core import process as _process
from ..post import endpoints as _endpoints
from ..post import judges as _judges
from ..post.conversation import Conversation as _Conversation
from ..post.conversation import Role
from ..post.conversation import Turn as _Turn
from ..post.endpoints import Effort, Speed, Thinking, Tier
from .build import primitive
from .run import Paste as _Paste
from .run import apply, here, lacking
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
    NEOPROXY = "NEOPROXY"


class Judge(str, Enum):
    """Who answers a yes-or-no question with a probability."""
    OPENAI = "OPENAI_DECISIONS"
    OPENROUTER = "OPENROUTER_DECISIONS"


class Compare(str, Enum):
    """What to look for in a text."""
    EQUALS = "is"
    DIFFERS = "is not"
    CONTAINS = "contains"
    LACKS = "does not contain"
    STARTS = "starts with"
    ENDS = "ends with"
    EMPTY = "is empty"
    MATCHES = "matches the pattern"


class Size(str, Enum):
    EQUAL = "is"
    DIFFERENT = "is not"
    MORE = "is more than"
    AT_LEAST = "is at least"
    LESS = "is less than"
    AT_MOST = "is at most"


class Operation(str, Enum):
    ADD = "plus"
    SUBTRACT = "minus"
    MULTIPLY = "times"
    DIVIDE = "divided by"
    REMAINDER = "remainder after dividing by"


class Rounding(str, Enum):
    NEAREST = "nearest"
    UP = "up"
    DOWN = "down"


class Case(str, Enum):
    LOWER = "lower case"
    UPPER = "UPPER CASE"
    TITLE = "Every Word"
    SENTENCE = "Every sentence"


class Pieces(str, Enum):
    """Where a text is cut."""
    LINES = "lines"
    WORDS = "words"
    SENTENCES = "sentences"
    PARAGRAPHS = "paragraphs"
    SEPARATOR = "separator"


class Unit(str, Enum):
    CHARACTERS = "characters"
    WORDS = "words"
    LINES = "lines"


class Side(str, Enum):
    START = "from the start"
    END = "from the end"


class Moment(str, Enum):
    """How the time is written."""
    DATE_AND_TIME = "date and time"
    DATE = "date"
    TIME = "time"
    WEEKDAY = "day of the week"
    LONG_DATE = "date in words"
    FILE_NAME = "for a file name"


CHOICES = [Method, Provider, Effort, Thinking, Tier, Speed, Role, Judge, Compare, Size, Operation, Rounding, Case, Pieces, Unit, Side,
           Moment]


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


@primitive("Values", "Whole number", noun="quantity", out="number")
def whole_number(*, value: int = 0) -> int:
    """A number without a fraction that is always the same."""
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


@primitive("Files", "Load JSON", noun="loaded", kinds={"file": "file", "type": "type", "missing": "json"}, out="value", disk="reads",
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


@primitive("Files", "Save JSON", noun="saved", kinds={"file": "file"}, disk="replaces",
           help={"indent": "Spaces per level. 0 puts everything on one line."})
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


def _read(path):
    try:
        return path.read_text(encoding="utf-8")
    except UnicodeDecodeError:
        raise NodeProblem(f"{path.name} is not a text file. Choose another file.") from None


@primitive("Files", "Load File", noun="contents", kinds={"file": "file", "missing": "long"}, out="text", disk="reads",
           help={"file": "A name in the folder of this post-processor, or a complete path.",
                 "missing": "What to send when there is no such file. Without it, the run stops with a message."})
def load_file(*, file: str = "system_prompt.md", missing: str | None = None) -> str:
    """Read a text file."""
    path = _path(file)
    return missing if missing is not None and not path.exists() else _read(path)


@primitive("Files", "Save File", noun="written", kinds={"file": "file"}, disk="replaces")
def save_file(text: str, *, file: str = "note.txt") -> None:
    """Write the text to a file. What was in the file is replaced."""
    _write(_path(file), text)


@primitive("Files", "Append Line", noun="logged", kinds={"file": "file"})
def append_line(text: str, *, file: str = "log.txt") -> None:
    """Add the text as a new line at the end of a file."""
    path = _path(file)
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as opened:
        opened.write(text + "\n")


@primitive("Files", "File Exists", noun="found_file", kinds={"file": "file"}, out="answer")
def file_exists(*, file: str = "conversation.json") -> bool:
    """Whether there is such a file."""
    return _path(file).is_file()


@primitive("Files", "List Folder", noun="files", out="names",
           help={"folder": "A folder in the folder of this post-processor, or a complete path. A dot is that folder itself.",
                 "pattern": "Which names to list. *.txt is every name that ends with .txt."})
def list_folder(*, folder: str = ".", pattern: str = "*") -> list[str]:
    """The files in a folder, by name. Each can go into the file property of another node."""
    place = _path(folder)
    if not place.is_dir():
        raise NodeProblem(f"There is no folder {folder}.")
    return sorted(str(Path(folder) / path.name) for path in place.glob(pattern or "*") if path.is_file())


# JSON ----------------------------------------------------------------------------------------


@primitive("JSON", "Read JSON text", noun="parsed", kinds={"type": "type"}, out="value",
           help={"type": "What the text contains. The output wire carries this type."})
def parse_json(text: str, *, type: str = "dict[str, Any]") -> By("type"):
    """Turn JSON text, such as a model's answer, into a value. A code fence around it is ignored."""
    fenced = re.fullmatch(r"\s*```\w*\n(.*?)\n?\s*```\s*", text, re.S)
    try:
        return json.loads(fenced[1] if fenced else text)
    except json.JSONDecodeError as error:
        raise NodeProblem(f"This text is not valid JSON. Line {error.lineno}: {error.msg}.") from None


@primitive("JSON", "Write JSON text", noun="encoded", out="text", help={"indent": "Spaces per level. 0 puts everything on one line."})
def to_json(value: Any, *, indent: int = 2) -> str:
    """Turn a value into JSON text."""
    return _json(value, indent)


def _json(value, indent=2):
    try:
        return json.dumps(value, indent=indent or None, ensure_ascii=False, allow_nan=False)
    except (TypeError, ValueError) as error:
        raise NodeProblem(f"This cannot be written as JSON. {error}.") from None


def _shown(value):
    """A value as a person would write it in a text."""
    if isinstance(value, float) and value.is_integer():
        value = int(value)
    return value if isinstance(value, str) else _json(value)


# Conversation --------------------------------------------------------------------------------


@primitive("Conversation", "Append User", noun="asked", out="conversation")
def append_user(conversation: Turns, text: str) -> Turns:
    """The conversation with one more thing that you said."""
    return [*conversation, {"role": "user", "content": text}]


@primitive("Conversation", "Append Assistant", noun="answered", out="conversation")
def append_assistant(conversation: Turns, text: str) -> Turns:
    """The conversation with one more thing that the assistant said."""
    return [*conversation, {"role": "assistant", "content": text}]


@primitive("Conversation", "Append Turn", noun="continued", out="conversation", help={"role": "Who said it."})
def append_turn(conversation: Turns, text: str, *, role: Role = Role.USER) -> Turns:
    """The conversation with one more turn, said by whom you choose."""
    return [*conversation, {"role": role.value, "content": text}]


@primitive("Conversation", "New Conversation", noun="chat", out="conversation")
def new_conversation(text: str | None = None) -> Turns:
    """A conversation that starts with this text. Without a text it is empty."""
    return [] if text is None else [{"role": "user", "content": text}]


@primitive("Conversation", "New Turn", noun="said", out="turn", help={"role": "Who said it."})
def new_turn(text: str, *, role: Role = Role.USER) -> dict[str, str]:
    """One turn of a conversation, made from a text."""
    return {"role": role.value, "content": text}


@primitive("Conversation", "Turn Text", noun="spoken", out="text")
def turn_text(turn: dict[str, str]) -> str:
    """What was said in a turn, without who said it."""
    if "content" not in turn:
        raise NodeProblem("This is not a turn, because it has no content. Connect a turn of a conversation.")
    return turn["content"]


@primitive("Conversation", "Last Turn", noun="latest", out="turn", help={"role": "Look only at what this one said. Empty is anybody."})
def last_turn(conversation: Turns, *, role: Role | None = None) -> dict[str, str] | None:
    """The newest turn, or nothing when there is none."""
    return next((turn for turn in reversed(conversation) if role is None or turn["role"] == role.value), None)


@primitive("Conversation", "Keep Last Turns", noun="recent", out="conversation",
           help={"count": "How many turns to keep at most.",
                 "start_with_user": "Also drop turns until you are the first to speak. Some models need this."})
def keep_turns(conversation: Turns, *, count: int = 20, start_with_user: bool = True) -> Turns:
    """Only the newest turns, so that a long conversation stays affordable."""
    kept = conversation[max(0, len(conversation) - max(0, count)):]
    while start_with_user and kept and kept[0]["role"] != "user":
        kept = kept[1:]
    return kept


@primitive("Conversation", "Conversation as Text", noun="script", out="text")
def conversation_text(conversation: Turns, *, user: str = "User", assistant: str = "Assistant") -> str:
    """The whole conversation as one text, with a name before each turn."""
    names = {"user": user, "assistant": assistant}
    return "\n\n".join(f"{names.get(turn['role'], turn['role'])}: {turn['content']}" for turn in conversation)


# Models --------------------------------------------------------------------------------------


@primitive("Models", "Endpoint", noun="provider", kinds={"model": "model"}, out="endpoint")
def endpoint(*, provider: Provider = Provider.ANTHROPIC, model: str = "claude-opus-5-6", reasoning: Effort | None = None,
             thinking: Thinking | None = None, tier: Tier | None = None, speed: Speed | None = None,
             max_tokens: int | None = None, cache: bool = False, timeout: float | None = None) -> Endpoint:
    """Which model answers, where it is, and how it is set. `timeout` is in seconds, 60 when left out."""
    settings = dict(effort=reasoning, thinking=thinking, tier=tier, speed=speed, max_tokens=max_tokens, cache=cache or None,
                    timeout=timeout)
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


@primitive("Models", "Ask", noun="response", out="text",
           help={"system": "What the model should do with every text. It may stay empty."})
async def ask(endpoint: Endpoint, text: str, system: str | None = None) -> str:
    """Send one text to a model and give back its answer as text."""
    said = _Conversation(system=system)
    said.append_user(text)
    return (await getattr(_endpoints, endpoint.provider.value).send(said, model=endpoint.model, **endpoint.settings)).text


@primitive("Models", "Yes or No", noun="verdict", kinds={"question": "long"},
           help={"question": "A question about the text that can be answered with yes or no.",
                 "at_least": "How probable yes has to be, from 0 to 1, for the answer to be yes."})
async def judge(text: str, *, question: str = "Is this a question?", at_least: float = 0.5, provider: Judge = Judge.OPENAI,
                model: str = "gpt-6-luna") -> {"answer": bool, "probability": float}:
    """Ask a model a yes-or-no question about the text."""
    if not question.strip():
        raise NodeProblem("Write a question in the properties.")
    chance = await _judges.ask(getattr(_endpoints, provider.value), question, text, model=model)
    return {"answer": chance >= at_least, "probability": chance}


@primitive("Models", "Sort into One", noun="category",
           help={"options": "Each name with a description of the texts that belong there.",
                 "at_least": "How well the best one has to fit, from 0 to 1. Otherwise no name is sent."})
async def classify(text: str, *, options: dict[str, str] = {"note": "A note to self", "message": "A message to somebody"},
                   at_least: float = 0.5, provider: Judge = Judge.OPENAI,
                   model: str = "gpt-6-luna") -> {"name": str | None, "probability": float}:
    """Let a model choose which of your descriptions fits the text best."""
    best = await _judges.pick_one(getattr(_endpoints, provider.value), options, text, model=model)
    return {"name": best.name if best.score >= at_least else None, "probability": best.score}


async def _usable(waiting, order):
    """The first of these that is there. A failure counts only when nothing else came."""
    failed = None
    try:
        for item in order:
            try:
                if (found := await item) not in (None, ""):
                    return found
            except Exception as error:
                failed = error
    finally:
        for item in waiting:
            item.cancel()
        await asyncio.gather(*waiting, return_exceptions=True)
    if failed:
        raise failed


@primitive("Models", "Fastest", noun="winner", count=2, out="value", early=True)
async def fastest(*answer: A) -> A:
    """The answer that arrives first. One that fails or is empty is passed over."""
    waiting = [asyncio.ensure_future(item) for item in answer]
    return await _usable(waiting, asyncio.as_completed(waiting))


@primitive("Models", "Fallback", noun="rescued", count=2, out="value", early=True)
async def fallback(*answer: A) -> A:
    """The first input that works, from top to bottom. The next one is used when one fails or is empty."""
    waiting = [asyncio.ensure_future(item) for item in answer]
    return await _usable(waiting, waiting)


@primitive("Models", "Time Limit", noun="punctual", out="value", early=True)
async def time_limit(value: A, *, seconds: float = 10) -> A:
    """Send the value on, or fail when it takes too long. Put Fallback after it to use something else then."""
    try:
        return await asyncio.wait_for(value, seconds)
    except TimeoutError:
        raise NodeProblem(f"Nothing arrived within {seconds:g} seconds.") from None


# Logic ---------------------------------------------------------------------------------------


def _matches(text, test, other, ignore_case):
    if test is Compare.MATCHES:
        return bool(_pattern(other, ignore_case).search(text))
    if ignore_case:
        text, other = text.casefold(), other.casefold()
    return {Compare.EQUALS: text == other, Compare.DIFFERS: text != other, Compare.CONTAINS: other in text,
            Compare.LACKS: other not in text, Compare.STARTS: text.startswith(other), Compare.ENDS: text.endswith(other),
            Compare.EMPTY: not text.strip()}[test]


def _pattern(pattern, ignore_case):
    try:
        return re.compile(pattern, re.M | (re.I if ignore_case else 0))
    except re.error as error:
        raise NodeProblem(f"The pattern {pattern!r} is not complete: {error}.") from None


@primitive("Logic", "Compare Text", noun="matching", out="answer")
def compare_text(text: str, *, test: Compare = Compare.CONTAINS, other: str = "", ignore_case: bool = True) -> bool:
    """Whether the text is, contains, starts with or ends with another text."""
    return _matches(text, test, other, ignore_case)


@primitive("Logic", "Compare Numbers", noun="measured", out="answer")
def compare_numbers(number: float, *, test: Size = Size.MORE, other: float = 0) -> bool:
    """Whether a number is more than, less than or the same as another."""
    return {Size.EQUAL: number == other, Size.DIFFERENT: number != other, Size.MORE: number > other,
            Size.AT_LEAST: number >= other, Size.LESS: number < other, Size.AT_MOST: number <= other}[test]


@primitive("Logic", "Same", noun="equal", out="answer")
def same(one: Any, other: Any) -> bool:
    """Whether two values of any kind are the same."""
    return one == other


@primitive("Logic", "Not", noun="reversed_answer", out="answer")
def opposite(condition: bool) -> bool:
    """No for yes, and yes for no."""
    return not condition


@primitive("Logic", "All of", noun="every", count=2, out="answer")
def all_of(*condition: bool) -> bool:
    """Yes when every input is yes."""
    return all(condition)


@primitive("Logic", "Any of", noun="either", count=2, out="answer")
def any_of(*condition: bool) -> bool:
    """Yes when at least one input is yes."""
    return any(condition)


@primitive("Logic", "When", noun="allowed", out="value")
def when(value: A, condition: bool) -> A | None:
    """Send the value on if the condition is yes. Otherwise nothing after this runs."""
    return value if condition else None


@primitive("Logic", "Route", noun="routed")
def route(value: A, condition: bool) -> {"yes": A | None, "no": A | None}:
    """Send the value out at yes or at no. Only what is connected there runs."""
    return {"yes": value if condition else None, "no": None if condition else value}


@primitive("Logic", "Choose", noun="chosen", out="value")
def choose(condition: bool, yes: A, no: B) -> A | B:
    """One of two values, depending on the condition."""
    return yes if condition else no


@primitive("Logic", "Or Else", noun="ensured", out="value")
def or_else(value: A | None, other: A) -> A:
    """The value, or the other one when there is nothing."""
    return other if value is None else value


@primitive("Logic", "First Present", noun="present", count=2, out="value")
def first_present(*value: A | None) -> A | None:
    """The first input that has something in it. This joins the two ways of a Route again."""
    return next((item for item in value if item is not None), None)


@primitive("Logic", "Is Present", noun="there", out="answer")
def is_present(value: Any | None) -> bool:
    """Whether anything arrived."""
    return value is not None


@primitive("Logic", "Require", noun="approved", out="value", help={"message": "What to tell you when the condition is no."})
def require(value: A, condition: bool, *, message: str = "This cannot go on.") -> A:
    """Send the value on if the condition is yes. Otherwise stop everything with a message."""
    if not condition:
        raise NodeProblem(message)
    return value


@primitive("Logic", "Stop", noun="stopped")
def stop(message: str) -> None:
    """Stop everything and show this message, as soon as one arrives."""
    raise NodeProblem(message)


# Lists and dictionaries ----------------------------------------------------------------------


@primitive("Lists", "Append", noun="extended", count=1, out="items")
def append(items: list[A], *item: A) -> list[A]:
    """The list with these items added at the end, in the order of the inputs."""
    return [*items, *item]


@primitive("Lists", "Make List", noun="collected", count=2, out="items")
def make_list(*item: A) -> list[A]:
    """A list of these items, in the order of the inputs."""
    return [*item]


@primitive("Lists", "Extend", noun="combined", out="items")
def extend(items: list[A], *more: list[A]) -> list[A]:
    """The list with everything in the other lists added at the end."""
    return [*items, *(item for one in more for item in one)]


@primitive("Lists", "Flatten", noun="flat", out="items")
def flatten(items: list[list[A]]) -> list[A]:
    """One list with everything that is in the lists inside this list."""
    return [item for one in items for item in one]


@primitive("Lists", "First", noun="earliest", out="item")
def first(items: list[A]) -> A | None:
    """The first item, or nothing when the list is empty."""
    return items[0] if items else None


@primitive("Lists", "Last", noun="final", out="item")
def last(items: list[A]) -> A | None:
    """The last item, or nothing when the list is empty."""
    return items[-1] if items else None


def _index(position):
    if position == 0:
        raise NodeProblem("Positions start at 1. Use -1 for the last one.")
    return position - 1 if position > 0 else position


@primitive("Lists", "Item at", noun="picked", out="item", help={"position": "1 is the first item, and -1 is the last."})
def item_at(items: list[A], *, position: int = 1) -> A | None:
    """The item at a position, or nothing when the list is shorter."""
    index = _index(position)
    return items[index] if -len(items) <= index < len(items) else None


@primitive("Lists", "Take", noun="taken", out="items")
def take(items: list[A], *, count: int = 5, side: Side = Side.START) -> list[A]:
    """Some items from the start or the end of the list."""
    count = max(0, count)
    return items[:count] if side is Side.START else items[max(0, len(items) - count):]


@primitive("Lists", "Skip", noun="remaining", out="items")
def skip(items: list[A], *, count: int = 1, side: Side = Side.START) -> list[A]:
    """The list without some items at the start or the end."""
    count = max(0, count)
    return items[count:] if side is Side.START else items[:max(0, len(items) - count)]


@primitive("Lists", "Count", noun="tally", out="number")
def count_items(items: list[Any] | dict[str, Any]) -> int:
    """How many items there are."""
    return len(items)


@primitive("Lists", "Reverse", noun="backwards", out="items")
def reverse(items: list[A]) -> list[A]:
    """The list from back to front."""
    return items[::-1]


@primitive("Lists", "Sort", noun="ordered", out="items",
           help={"field": "Which field to sort dictionaries by. Empty compares the items themselves."})
def sort(items: list[A], *, field: str = "", descending: bool = False) -> list[A]:
    """The list in order, from small to large or from A to Z."""
    try:
        return sorted(items, key=(lambda item: item[field]) if field else None, reverse=descending)
    except KeyError:
        raise NodeProblem(f"Not every item has a field {field!r}.") from None
    except TypeError:
        raise NodeProblem("These items cannot be put in order. Give the name of a field that is text or a number in all of them.") from None


@primitive("Lists", "Remove Repeats", noun="distinct", out="items")
def unique(items: list[A]) -> list[A]:
    """The list with each item only once, where it came first."""
    return [item for index, item in enumerate(items) if item not in items[:index]]


@primitive("Lists", "Contains Item", noun="included", out="answer")
def has_item(items: list[Any], item: Any) -> bool:
    """Whether the item is in the list."""
    return item in items


@primitive("Lists", "Filter", noun="filtered",
           help={"field": "Which field of a dictionary to look at. Empty looks at the item itself.",
                 "other": "What to compare with."})
def filter_items(items: list[A], *, field: str = "", test: Compare = Compare.CONTAINS, other: str = "",
                 ignore_case: bool = True) -> {"kept": list[A], "rest": list[A]}:
    """Divide a list into the items that pass a test and the rest."""
    result = {"kept": [], "rest": []}
    for item in items:
        value = item.get(field, "") if field and isinstance(item, dict) else item
        result["kept" if _matches(_shown(value), test, other, ignore_case) else "rest"].append(item)
    return result


@primitive("Lists", "Field of Each", noun="column", out="items")
def pluck(items: list[dict[str, A]], *, field: str = "content") -> list[A]:
    """One field of every dictionary in a list. Those without the field are left out."""
    return [item[field] for item in items if field in item]


async def _each(node, items, same, at_once):
    """Run a node for every item, some at the same time. The results are in the order of the items."""
    from .mine import known
    spec, free = known(node).spec, asyncio.Semaphore(max(1, at_once))

    async def one(index, item):
        async with free:
            try:
                return await apply(spec, (item, *same), index)
            except NodeProblem as error:
                raise NodeProblem(f"Item {index + 1}: {error}") from None
    running = [asyncio.ensure_future(one(index, item)) for index, item in enumerate(items)]
    try:
        return spec, await asyncio.gather(*running)
    finally:
        for task in running:
            task.cancel()


_EACH = {"node": "It gets the item in its first input.", "at_once": "How many items it works on at the same time."}
_SAME = "Goes into the next inputs of the node, the same for every item."


@primitive("Lists", "For Each", noun="results", count=0, out="items", kinds={"node": "node", "type": "type"},
           help={**_EACH, "same": _SAME, "type": "What the list of results is."})
async def for_each(items: list[Any], *same: Any, node: str = "", type: str = "list[str]", at_once: int = 4) -> By("type"):
    """Run a node for every item of a list, and collect what comes out in the same order."""
    spec, made = await _each(node, items, same, at_once)
    return made if spec.outputs else []


@primitive("Lists", "Keep If", noun="passed", count=0, kinds={"node": "node"},
           help={**_EACH, "node": "It gets the item in its first input, and answers yes or no.", "same": _SAME})
async def keep_if(items: list[A], *same: Any, node: str = "", at_once: int = 4) -> {"kept": list[A], "rest": list[A]}:
    """Divide a list into the items for which a node answers yes, and the rest. No answer is not a yes."""
    spec, made = await _each(node, items, same, at_once)
    if made and not spec.outputs or any(answer is not None and not isinstance(answer, bool) for answer in made):
        raise NodeProblem(f"{spec.title} has to answer yes or no here. Its output is {spec.outputs[0].type if spec.outputs else 'nothing'}.")
    return {"kept": [item for item, yes in zip(items, made) if yes], "rest": [item for item, yes in zip(items, made) if not yes]}


@primitive("Lists", "Fold", noun="folded", count=0, kinds={"node": "node", "type": "type"},
           help={"node": "It gets the result so far in its first input and the item in its second.", "same": _SAME,
                 "type": "What the result is."})
async def fold(items: list[Any], start: Any, *same: Any, node: str = "", type: str = "str") -> By("type"):
    """Go through a list with one result that a node changes at every item. It begins as the start. Empty items change nothing."""
    from .mine import known
    spec = known(node).spec
    for index, item in enumerate(items):
        if item is None and start is not None and lacking(spec, (start, item)):
            continue
        try:
            start = await apply(spec, (start, item, *same), index)
        except NodeProblem as error:
            raise NodeProblem(f"Item {index + 1}: {error}") from None
    return start


@primitive("Lists", "Repeat", noun="copies", out="items")
def repeat(item: A, *, times: int = 3) -> list[A]:
    """A list with the same item several times."""
    return [item] * times


@primitive("Lists", "Count Up", noun="sequence", out="numbers", help={"end": "The last number. It is in the list as well."})
def count_up(*, start: int = 1, end: int = 10, step: int = 1) -> list[int]:
    """A list of numbers, such as 1 to 10. A step below 0 counts down."""
    if step == 0:
        raise NodeProblem("The step cannot be 0, because the counting would never end.")
    return [*range(start, end + (1 if step > 0 else -1), step)]


def _names(names):
    return [name.strip() for name in names.split(",") if name.strip()]


@primitive("Dictionaries", "Make Dictionary", noun="record", count=2, out="object",
           help={"names": "The name of each input from top to bottom, with commas between them."})
def make_dictionary(*value: A, names: str = "first, second") -> dict[str, A]:
    """A dictionary in which each input has a name."""
    called = _names(names)
    if len(called) != len(value) or len({*called}) != len(called):
        raise NodeProblem(f"Give {len(value)} different names, one for each input. There are {len({*called})}.")
    return dict(zip(called, value))


@primitive("Dictionaries", "Get Field", noun="field", kinds={"type": "type"}, out="value")
def get_field(object: dict[str, Any], *, field: str = "content", type: str = "str") -> By("type"):
    """One field of a dictionary."""
    if field not in object:
        raise NodeProblem(f"There is no field {field!r}. It has {', '.join(map(str, object)) or 'none'}.")
    return object[field]


@primitive("Dictionaries", "Get by Path", noun="reached", kinds={"type": "type"}, out="value",
           help={"path": "Names with dots between them. A number is a position in a list, and 1 is the first."})
def get_path(value: dict[str, Any] | list[Any], *, path: str = "answers.1.text", type: str = "str | None") -> By("type"):
    """Something deep inside a value, or nothing when it is not there."""
    for step in path.split("."):
        if isinstance(value, list) and re.fullmatch(r"-?\d+", step):
            value = item_at(value, position=int(step))
        else:
            value = value.get(step) if isinstance(value, dict) else None
    return value


@primitive("Dictionaries", "Set Field", noun="updated", out="object")
def set_field(object: dict[str, A], value: B, *, field: str = "content") -> dict[str, A | B]:
    """The dictionary with one field added or replaced."""
    return {**object, field: value}


@primitive("Dictionaries", "Remove Field", noun="reduced", out="object")
def remove_field(object: dict[str, A], *, field: str = "content") -> dict[str, A]:
    """The dictionary without one of its fields."""
    return {key: value for key, value in object.items() if key != field}


@primitive("Dictionaries", "Has Field", noun="known", out="answer")
def has_field(object: dict[str, Any], *, field: str = "content") -> bool:
    """Whether the dictionary has this field."""
    return field in object


@primitive("Dictionaries", "Merge", noun="merged", count=2, out="object")
def merge(*object: dict[str, A]) -> dict[str, A]:
    """One dictionary with the fields of all. A later input wins when two have the same field."""
    return {key: value for one in object for key, value in one.items()}


@primitive("Dictionaries", "Field Names", noun="labels", out="names")
def keys(object: dict[str, Any]) -> list[str]:
    """The names of all fields, as a list."""
    return [*object]


@primitive("Dictionaries", "Field Values", noun="parts", out="items")
def values(object: dict[str, A]) -> list[A]:
    """What is in all fields, as a list."""
    return [*object.values()]


# Text ----------------------------------------------------------------------------------------


@primitive("Text", "Strip", noun="stripped", out="text")
def strip(text: str) -> str:
    """The text without spaces and empty lines around it."""
    return text.strip()


@primitive("Text", "Join Texts", noun="joined", kinds={"separator": "long"}, count=2, out="text",
           help={"separator": "What stands between the texts. The default is a new line."})
def join(*text: str | None, separator: str = "\n") -> str:
    """One text made of several. An input with nothing in it is left out."""
    return separator.join(item for item in text if item is not None)


@primitive("Text", "Join List", noun="sentence", kinds={"separator": "long"}, out="text",
           help={"separator": "What stands between the items. The default is a new line."})
def join_items(items: list[Any], *, separator: str = "\n") -> str:
    """One text made of everything in a list."""
    return separator.join(map(_shown, items))


@primitive("Text", "Template", noun="filled", kinds={"text": "long"}, count=1, out="text",
           help={"text": "{1} is replaced by the first input, {2} by the second, and {name} by the input with that name.",
                 "names": "Names for the inputs from top to bottom, with commas between them. It may stay empty."})
def template(*value: Any, text: str = "Text: {1}", names: str = "") -> str:
    """A text with gaps that the inputs fill."""
    shown = [_shown(item) for item in value]
    known = {str(index): item for index, item in enumerate(shown, 1)} | dict(zip(_names(names), shown))

    def fill(gap):
        if gap[1] not in known:
            raise NodeProblem(f"Nothing is connected for {gap[0]}. The text can use " + ", ".join(f"{{{name}}}" for name in known) + ".")
        return known[gap[1]]
    return re.sub(r"\{(\w+)\}", fill, text)


@primitive("Text", "Split", noun="pieces", out="items",
           help={"separator": "Where to cut when you cut at a separator.", "skip_empty": "Leave out pieces with nothing in them."})
def split(text: str, *, into: Pieces = Pieces.LINES, separator: str = ",", skip_empty: bool = True) -> list[str]:
    """Cut a text into a list of lines, words, sentences, paragraphs or pieces."""
    if into is Pieces.SEPARATOR and not separator:
        raise NodeProblem("Give a separator to cut at.")
    cut = {Pieces.LINES: r"\r?\n", Pieces.WORDS: r"\s+", Pieces.SENTENCES: r"(?<=[.!?])\s+", Pieces.PARAGRAPHS: r"\n\s*\n",
           Pieces.SEPARATOR: re.escape(separator)}[into]
    pieces = [piece.strip() for piece in re.split(cut, text)]
    return [piece for piece in pieces if piece or not skip_empty]


@primitive("Text", "Change Case", noun="recased", out="text")
def change_case(text: str, *, to: Case = Case.SENTENCE) -> str:
    """The text in small or capital letters, or with a capital at the start of each word or sentence."""
    if to in (Case.LOWER, Case.UPPER):
        return text.lower() if to is Case.LOWER else text.upper()
    starts = r"(^|\s)\w" if to is Case.TITLE else r"(^\s*|[.!?]\s+)\w"
    return re.sub(starts, lambda found: found[0].upper(), text)


@primitive("Text", "Length", noun="size", out="number")
def length(text: str, *, unit: Unit = Unit.CHARACTERS) -> int:
    """How many characters, words or lines a text has."""
    return len({Unit.CHARACTERS: text, Unit.WORDS: text.split(), Unit.LINES: text.splitlines()}[unit])


@primitive("Text", "Shorten", noun="shortened", out="text", help={"limit": "How many characters the result has at most."})
def shorten(text: str, *, limit: int = 200, ending: str = "…") -> str:
    """The text cut off when it is too long, with an ending that shows it."""
    return text if len(text) <= limit else (text[:max(0, limit - len(ending))].rstrip() + ending)[:max(0, limit)]


@primitive("Text", "Part of Text", noun="excerpt", out="text",
           help={"start": "The first character to keep. 1 is the first, and -1 is the last.",
                 "end": "The last character to keep. -1 is the end of the text."})
def part(text: str, *, start: int = 1, end: int = -1) -> str:
    """The characters from one position to another."""
    return text[_index(start):None if end == -1 else _index(end) + 1]


@primitive("Text", "Replace", noun="replaced", kinds={"find": "long", "by": "long"}, out="text")
def replace(text: str, *, find: str = "", by: str = "", ignore_case: bool = False) -> str:
    """The text with something in it replaced everywhere."""
    return re.sub(re.escape(find), lambda _: by, text, flags=re.I if ignore_case else 0) if find else text


@primitive("Text", "Replace Pattern", noun="rewritten", out="text",
           help={"pattern": "A regular expression, such as \\d+ for any number.", "by": "\\1 puts in what the first brackets found."})
def replace_pattern(text: str, *, pattern: str = r"\s+", by: str = " ", ignore_case: bool = False) -> str:
    """The text with everything that looks like the pattern replaced."""
    try:
        return _pattern(pattern, ignore_case).sub(by, text)
    except (re.error, IndexError) as error:
        raise NodeProblem(f"{by!r} cannot be put in: {error}.") from None


@primitive("Text", "Find Pattern", noun="hit", out="text",
           help={"pattern": "A regular expression, such as \\d+ for any number. With brackets, only what is in the first ones is sent."})
def find_pattern(text: str, *, pattern: str = r"\d+", ignore_case: bool = False) -> str | None:
    """The first piece of the text that looks like the pattern, or nothing."""
    found = _pattern(pattern, ignore_case).search(text)
    return found and found[1 if found.re.groups else 0]


@primitive("Text", "Find All", noun="hits", out="items",
           help={"pattern": "A regular expression, such as \\d+ for any number. With brackets, only what is in the first ones is sent."})
def find_all(text: str, *, pattern: str = r"\d+", ignore_case: bool = False) -> list[str]:
    """Every piece of the text that looks like the pattern."""
    return [found[1 if found.re.groups else 0] or "" for found in _pattern(pattern, ignore_case).finditer(text)]


@primitive("Text", "Text Between", noun="middle", out="text")
def between(text: str, *, start: str = "(", end: str = ")") -> str | None:
    """What stands between two marks, or nothing when they are not both there."""
    _, opened, rest = text.partition(start) if start else ("", True, text)
    inside, closed, _ = rest.partition(end) if end else (rest, True, "")
    return inside if opened and closed else None


@primitive("Text", "Surround", noun="surrounded", kinds={"before": "long", "after": "long"}, out="text")
def surround(text: str, *, before: str = "", after: str = "") -> str:
    """The text with something put before and after it."""
    return before + text + after


@primitive("Text", "Wrap in Tags", noun="tagged", out="text", help={"tag": "The name only, without < and >."})
def wrap_tag(text: str, *, tag: str = "transcript") -> str:
    """The text between two tags, so that a model sees where it starts and ends."""
    return f"<{tag}>\n{text}\n</{tag}>"


@primitive("Text", "Unwrap Tags", noun="untagged", out="text", help={"tag": "The name only, without < and >."})
def unwrap_tag(text: str, *, tag: str = "answer") -> str | None:
    """What stands between two tags, or nothing when the tags are not there."""
    name = re.escape(tag)
    found = re.search(rf"<{name}(?:\s[^>]*)?>(.*?)</{name}\s*>", text, re.S)
    return found and found[1].strip()


@primitive("Text", "Take Off Tags", noun="bare", out="text", help={"tag": "The name only, without < and >."})
def strip_tag(text: str, *, tag: str = "transcript") -> str:
    """The text without a tag before and after it. Without such tags it stays as it is, and a tag inside it always stays."""
    return text.strip().removeprefix(f"<{tag}>").removesuffix(f"</{tag}>").strip()


@primitive("Text", "To Text", noun="shown", out="text")
def to_text(value: Any) -> str:
    """Any value as text. A list or a dictionary becomes JSON."""
    return _shown(value)


# Numbers -------------------------------------------------------------------------------------


@primitive("Numbers", "To Number", noun="numeric", out="number")
def to_number(text: str) -> float | None:
    """The number that is written in the text, or nothing when it is not a number."""
    try:
        found = float(text)
    except ValueError:
        return None
    return found if math.isfinite(found) else None


@primitive("Numbers", "Calculate", noun="calculated", out="number")
def calculate(number: float, *, operation: Operation = Operation.ADD, other: float = 1) -> float:
    """Add, subtract, multiply or divide two numbers."""
    if other == 0 and operation in (Operation.DIVIDE, Operation.REMAINDER):
        raise NodeProblem("A number cannot be divided by 0.")
    return {Operation.ADD: lambda: number + other, Operation.SUBTRACT: lambda: number - other,
            Operation.MULTIPLY: lambda: number * other, Operation.DIVIDE: lambda: number / other,
            Operation.REMAINDER: lambda: number % other}[operation]()


@primitive("Numbers", "Round", noun="rounded", out="number", help={"digits": "How many digits stay after the point."})
def round_number(number: float, *, digits: int = 2) -> float:
    """The number with fewer digits after the point."""
    return round(number, digits)


@primitive("Numbers", "To Whole Number", noun="whole", out="number")
def to_whole(number: float, *, rounding: Rounding = Rounding.NEAREST) -> int:
    """The number without its fraction. Use this where only a whole number fits."""
    return {Rounding.NEAREST: math.floor(number + 0.5), Rounding.UP: math.ceil(number), Rounding.DOWN: math.floor(number)}[rounding]


@primitive("Numbers", "Smallest", noun="least", count=2, out="number")
def smallest(*number: float) -> float:
    """The smallest of the inputs."""
    return min(number)


@primitive("Numbers", "Largest", noun="most", count=2, out="number")
def largest(*number: float) -> float:
    """The largest of the inputs."""
    return max(number)


@primitive("Numbers", "Total", noun="summed", out="number")
def total(numbers: list[float]) -> float:
    """All numbers in a list added up."""
    return sum(numbers)


# Time ----------------------------------------------------------------------------------------


_PATTERNS = {Moment.DATE_AND_TIME: "%Y-%m-%d %H:%M", Moment.DATE: "%Y-%m-%d", Moment.TIME: "%H:%M", Moment.WEEKDAY: "%A",
             Moment.LONG_DATE: "%A, %d %B %Y", Moment.FILE_NAME: "%Y-%m-%d_%H-%M-%S"}


@primitive("Time", "Now", noun="moment", out="text",
           help={"pattern": "Your own way to write it, such as %d.%m.%Y. It replaces the choice above."})
def now(*, show: Moment = Moment.DATE_AND_TIME, pattern: str = "") -> str:
    """The date or the time at this moment."""
    return datetime.now().strftime(pattern or _PATTERNS[show])


@primitive("Time", "Wait", noun="waited", out="value")
async def wait(value: A, *, seconds: float = 1) -> A:
    """Send the value on after a pause."""
    await asyncio.sleep(seconds)
    return value


# Out -----------------------------------------------------------------------------------------


@primitive("Output", "Paste", noun="pasted")
def paste(content: str, *, method: Method = Method.CHOSEN) -> None:
    """Paste the text into the window that you dictated to."""
    here().pastes.append(_Paste(content, "" if method is Method.CHOSEN else method.value))


@primitive("Output", "Copy", noun="copied")
def copy(text: str) -> None:
    """Put the text on the clipboard."""
    from ..deliver.desktop import copy_clipboard
    try:
        copy_clipboard(text)
    except RuntimeError as error:
        raise NodeProblem(f"The text was not copied: {error}.") from None


@primitive("Output", "Notify", noun="notified")
async def notify(text: str, *, title: str = "GRUVE") -> None:
    """Show a message on the desktop."""
    await _run(["notify-send", "--app-name=GRUVE", "--", title, text], "", 10)


async def _run(command, text, seconds):
    try:
        return await _process.run(command, text, seconds, here().folder)
    except FileNotFoundError:
        raise NodeProblem(f"There is no program {command[0]}. Install it, or check how it is written.") from None
    except RuntimeError as error:
        raise NodeProblem(f"{error}.") from None


# Advanced ------------------------------------------------------------------------------------


@primitive("Advanced", "Run Program", noun="printed", out="text",
           help={"text": "What the program reads. It may stay empty.",
                 "command": "The program and its options. Put quotes around an option with spaces.",
                 "seconds": "The program is ended when it takes longer."})
async def run_program(text: str = "", *, command: str = "sort", seconds: float = 30) -> str:
    """Give the text to a program on this computer and send on what it prints."""
    try:
        words = shlex.split(command)
    except ValueError:
        raise NodeProblem("A quote in the command is not closed.") from None
    if not words:
        raise NodeProblem("Write the name of a program in the properties.")
    return (await _run(words, text, seconds)).rstrip("\n")


@primitive("Advanced", "Python", noun="computed", kinds={"code": "long", "type": "type"}, out="value",
           help={"code": "One expression. The first input is called a, the second b, and so on.",
                 "type": "What the expression makes. The output wire carries this type."})
def python(*value: Any, code: str = "a", type: str = "Any") -> By("type"):
    """Work out one line of Python. Use this when no other node fits."""
    names = {chr(ord("a") + index): item for index, item in enumerate(value[:26])}
    try:
        return eval(code.strip(), {"re": re, "json": json, "math": math, **names})
    except Exception as error:
        raise NodeProblem(f"{error.__class__.__name__}: {error}") from None
