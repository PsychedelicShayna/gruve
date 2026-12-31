"""A conversation is a system prompt and a list of turns. You write the turns. An endpoint sends them.

    chat = Conversation(system="Fix the spelling. Return only the text.")
    chat.append_user("teh cat")
    reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna")
    chat.append_assistant(reply.text)

Nothing here talks to a provider, and nothing here decides where a conversation is kept.
`to_data()` gives plain lists and dictionaries. Write them to a file, keep them in a variable,
or use `save` and `load`, which do the file for you and nothing else.
"""
from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager
from dataclasses import dataclass, field
from enum import Enum
import json
from pathlib import Path


class Role(str, Enum):
    """Who said a turn."""
    SYSTEM = "system"
    USER = "user"
    ASSISTANT = "assistant"


@dataclass
class Turn:
    """One thing that was said.

    role:    Role.USER, Role.ASSISTANT or Role.SYSTEM.
    content: the text.
    cache:   ask the provider to cache everything up to and including this turn.
    meta:    yours. A time, a model name, a reply id. It is saved with the turn and never sent.
    """
    role: Role
    content: str
    cache: bool = False
    meta: dict = field(default_factory=dict)

    def __post_init__(self):
        try:
            self.role = Role(self.role)
        except ValueError:
            raise ValueError(f"A turn's role is Role.SYSTEM, Role.USER or Role.ASSISTANT, not {self.role!r}.") from None
        if not isinstance(self.content, str):
            raise TypeError(f"A turn's content is text, not {type(self.content).__name__}.")
        if not isinstance(self.meta, dict):
            raise TypeError("A turn's meta is a dictionary.")

    def to_data(self) -> dict:
        """This turn as a plain dictionary. `cache` and `meta` appear only when set."""
        data = {"role": self.role.value, "content": self.content}
        if self.cache:
            data["cache"] = True
        if self.meta:
            data["meta"] = self.meta
        return data

    @classmethod
    def from_data(cls, data: dict) -> Turn:
        """The turn that `to_data()` wrote. Also reads a bare {"role": ..., "content": ...}."""
        if not isinstance(data, dict) or "role" not in data or "content" not in data:
            raise ValueError('A saved turn looks like {"role": "user", "content": "..."}.')
        return cls(data["role"], data["content"], bool(data.get("cache", False)), dict(data.get("meta") or {}))


class Conversation:
    """The system prompt and the turns, in order.

    system: the system prompt, or None. It is not one of the turns. Each endpoint puts it where
            its protocol wants it, so you never do.
    turns:  an ordinary list of Turn. Index it, slice it, delete from it, reorder it.

    Sending a conversation never changes it. Append the reply yourself when you want to keep it.
    """

    def __init__(self, system: str | None = None, turns=()):
        if system is not None and not isinstance(system, str):
            raise TypeError("The system prompt is text or None.")
        self.system = system
        self.turns: list[Turn] = [turn if isinstance(turn, Turn) else Turn.from_data(turn) for turn in turns]

    def __repr__(self):
        return f"Conversation(system={self.system!r}, turns={self.turns!r})"

    def __len__(self):
        return len(self.turns)

    def __eq__(self, other):
        return isinstance(other, Conversation) and (self.system, self.turns) == (other.system, other.turns)

    def append(self, turn: Turn) -> Conversation:
        """Add a Turn you built yourself, for example `reply.turn`."""
        if not isinstance(turn, Turn):
            raise TypeError("Append a Turn, or use append_user, append_assistant or append_system.")
        self.turns.append(turn)
        return self

    def append_user(self, text: str, *, cache: bool = False) -> Conversation:
        """Add what the user said."""
        return self.append(Turn(Role.USER, text, cache))

    def append_assistant(self, text: str, *, cache: bool = False) -> Conversation:
        """Add what the model said. Also for a turn the model never said, such as advice you wrote."""
        return self.append(Turn(Role.ASSISTANT, text, cache))

    def append_system(self, text: str) -> Conversation:
        """Add a system turn in the middle of the conversation.

        Chat completions and Responses send it where it stands. Messages sends it where it stands
        too, and Anthropic accepts that on its current models. An endpoint that cannot carry it
        prints one line that says what it did with it.
        """
        return self.append(Turn(Role.SYSTEM, text))

    def copy(self) -> Conversation:
        """An independent copy. Changing one does not change the other."""
        return Conversation(self.system, [Turn(t.role, t.content, t.cache, json.loads(json.dumps(t.meta)))
                                          for t in self.turns])

    def to_data(self) -> list[dict]:
        """The turns as plain data, without the system prompt. Store it any way you like."""
        return [turn.to_data() for turn in self.turns]

    @classmethod
    def from_data(cls, data, *, system: str | None = None) -> Conversation:
        """Build a conversation from what `to_data()` returned. You pass the system prompt again."""
        if not isinstance(data, (list, tuple)):
            raise ValueError("Saved turns are a list. An empty list is an empty conversation.")
        return cls(system, [Turn.from_data(item) for item in data])

    def save(self, path) -> Conversation:
        """Write `to_data()` as JSON. The same as `Path(path).write_text(json.dumps(chat.to_data()))`.

        A relative path is inside the post-processor's folder, because a run starts there.
        The file is replaced in one step, so a reader never sees half of it.
        """
        path = Path(path)
        scratch = path.with_name(path.name + ".part")
        scratch.write_text(json.dumps(self.to_data(), ensure_ascii=False, indent=1), encoding="utf-8")
        scratch.replace(path)
        return self

    @classmethod
    def load(cls, path, *, system: str | None = None) -> Conversation:
        """Read what `save` wrote. A file that does not exist is an empty conversation.

        The system prompt is not in the file. Pass the one you want this time.
        """
        try:
            text = Path(path).read_text(encoding="utf-8")
        except FileNotFoundError:
            return cls(system)
        try:
            return cls.from_data(json.loads(text), system=system)
        except ValueError as error:
            raise ValueError(f"{Path(path).name} is not a saved conversation. {error}") from None


@asynccontextmanager
async def lock(path):
    """Keep a file to yourself from reading it until you have saved it.

        async with lock("memory.json"):
            chat = Conversation.load("memory.json")
            ...
            chat.save("memory.json")

    Use it when two things change the same file: a deferred job of the last dictation can still
    run when the next dictation starts. Whoever comes second waits here until the first has left
    the block. It only holds back code that asks for the same lock, so every writer must use it.
    The lock is a hidden file beside yours, `.memory.json.lock`. It is released when the block
    ends, also after an error, and when the process dies.
    """
    import fcntl
    path = Path(path)
    with open(path.with_name(f".{path.name}.lock"), "w") as held:
        while True:
            try:
                fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                # Waiting must not stop the other nodes of this run, so it does not block.
                await asyncio.sleep(.02)
        yield
