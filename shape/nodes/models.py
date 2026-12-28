"""Asking models: for text, or for a decision."""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .envelope import Envelope, Out
from .running import Ticket, attempt, find_world, node, note

CLEAN = 'Fix punctuation and slips of the tongue. Keep the words and the meaning. Answer only with the text.'
EFFORTS = 'low', 'medium', 'high', 'xhigh', 'max'
# Provider, name, how long a stand-in takes to answer for it, and what it is known for.
CATALOG = (
    ('anthropic', 'claude-haiku-5-5', .9, 'quick'),
    ('anthropic', 'claude-sonnet-5-6', 1.8, 'balanced'),
    ('anthropic', 'claude-opus-5-6', 3.0, 'thorough'),
    ('anthropic', 'claude-fable-5-2', 3.4, 'most thorough'),
    ('openai', 'gpt-6-luna', .7, 'quick'),
    ('openai', 'gpt-6.1-terra', 1.6, 'balanced'),
    ('openai', 'gpt-6.3-astra', 2.8, 'thorough'),
    ('openrouter', 'typesafe/jev-1.16', .3, 'only decides'),
)
TIERS = 'standard', 'priority'


@dataclass(frozen=True)
class Model:
    """One model, with everything that belongs to choosing it.

    Click on it, on the canvas or in the code, to pick from a list. A node may ignore a part of it,
    but all of it is always there: provider, effort and tier have a value even if you leave them out.
    """

    name: str = 'claude-haiku-5-5'
    provider: str = ''        # Blank: the provider that the catalog has for this name.
    effort: str = 'low'       # low, medium, high, xhigh or max
    tier: str = 'priority'    # standard or priority

    def __post_init__(self):
        if not self.provider:
            known = next((provider for provider, name, *_ in CATALOG if name == self.name), None)
            if known is None:
                raise ValueError(f'Say which provider has {self.name}, as in Model({self.name!r}, provider="openai")')
            object.__setattr__(self, 'provider', known)

    @property
    def pace(self) -> float:
        return next((pace for _, name, pace, _ in CATALOG if name == self.name), 1.5)


class Text:
    """A text file, such as a prompt that several nodes share. The path starts at your folder.

    `Text('prompts/cleanup.md')` is read again for every run, so what you save there counts at once.
    """

    home = Path()

    def __init__(self, path: str):
        self.path = path

    def read(self) -> str:
        library = Path(__file__).parent
        place = library / self.path.removeprefix('gruve/') if self.path.startswith('gruve/') else Text.home / self.path
        try:
            return place.read_text(encoding='utf-8')
        except OSError:
            raise FileNotFoundError(f'There is no file {self.path}') from None

    def __str__(self) -> str:
        return self.read()

    def __repr__(self) -> str:
        return f'Text({self.path!r})'


def _ticket() -> Ticket:
    return attempt.get().ticket if attempt.get() else Ticket()


@node(makes='answer')
def ask(said: str, rules: str | Text = CLEAN, model: Model = Model('claude-haiku-5-5')):
    """Ask a model to do something with the words, and pass on its answer.

    `rules` says what to do. Use Text('prompts/cleanup.md') to keep it in a file of its own.
    It works inside your own nodes too: `ask(said, "Translate this to German.")` gives the answer.
    """
    answer, facts = find_world().ask(model, str(rules), str(said), _ticket())
    note(model=model.name, **facts)
    return answer


def weigh(said: Any, question: str, model: Model = Model('gpt-6-luna'), **options: str) -> Mapping[str, float]:
    """How well each option fits, from 0 to 1, as {'easy': 0.8, 'hard': 0.2}.

    Give each option as a word with its meaning: `easy='A short note', hard='Several ideas'`.
    """
    scores, facts = find_world().weigh(model, question, options, str(said), _ticket())
    note(**{f'{name}': score for name, score in scores.items()}, **facts)
    return scores


def choose(said: Any, question: str, model: Model = Model('gpt-6-luna'), **options: str) -> Out:
    """Let a model decide, and send the words that one way. This is an "or".

        @node(out=('easy', 'hard'))
        def sort(said):
            return choose(said, 'How much thought does this need?',
                          easy='A short note', hard='Several ideas that need an order')
    """
    scores = weigh(said, question, model, **options)
    return Out(**{max(scores, key=lambda name: scores[name]): said})


def matches(said: Any, question: str, model: Model = Model('gpt-6-luna'), above: float = .5, **options: str) -> Out:
    """Send a copy every way that fits, which may be several ways, or none. This is an "and"."""
    scores = weigh(said, question, model, **options)
    return Out(**{name: said for name, score in scores.items() if score > above})


@node(makes='best')
def pick(drafts: Envelope, question: str = 'Which of these says best what was meant?',
         model: Model = Model('gpt-6-luna')):
    """Compare several versions, and pass on the best. Wire them in under the rule `every`."""
    parts = drafts.parts or (drafts,)
    if len(parts) == 1:
        return parts[0]
    # Each version is named for the node that made it, so the decision can be read on the canvas.
    names = {f'{part.source or "version"}_{place}': part for place, part in enumerate(parts, 1)}
    scores = weigh(str(drafts), question, model, **{name: str(part) for name, part in names.items()})
    best = max(scores, key=lambda name: scores[name])
    note(picked=names[best].source)
    return names[best]
