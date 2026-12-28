"""The world a graph acts in: the models it can ask and the things it can do with text.

Nodes never paste, speak or call a provider themselves. They ask the world of the run, so the same
graph can be rehearsed in the editor, where nothing leaves the window, and used for dictation.
"""
from dataclasses import dataclass, field
import re
import sys

# What can be chosen for a Model, and for a rehearsal how long each one is pretended to take.
# The daily build should fill this from the providers that are signed in.
MODELS = {
    'openai/gpt-6-luna': ('Fast. Good for cleaning up speech.', 0.55),
    'anthropic/claude-haiku-5-5': ('Fast. Good for cleaning up speech.', 0.8),
    'xai/grok-4.3': ('Mid-size.', 1.1),
    'openai/gpt-6.1-terra': ('Mid-size.', 1.4),
    'anthropic/claude-sonnet-5-6': ('Mid-size.', 1.7),
    'openai/gpt-6.3-astra': ('Large. Slow for dictation.', 2.6),
    'anthropic/claude-opus-5-6': ('Large. Slow for dictation.', 3.2),
    'openai/gpt-6-luna-decisions': ('Answers with one label, for judge and score.', 0.25),
    'openrouter/typesafe/jev-1.16': ('Answers with one label, for judge and score.', 0.35),
}
EFFORT = {'minimal': 0.7, 'low': 1.0, 'medium': 1.6, 'high': 2.4}


@dataclass(frozen=True)
class Model:
    """Which model answers, and how hard it tries.

    It belongs to the library: a node takes one whole Model and cannot leave a part of it out. In the
    editor, double-click a Model(…) to choose each part from what exists.
    """
    name: str = 'anthropic/claude-haiku-5-5'
    effort: str = 'low'
    tier: str = 'priority'
    thinking: bool = False

    CHOICES = {'name': tuple(MODELS), 'effort': tuple(EFFORT), 'tier': ('priority', 'standard', 'flex')}

    def __post_init__(self):
        for part, allowed in self.CHOICES.items():
            if part != 'name' and getattr(self, part) not in allowed:
                raise ValueError(f'Model {part} is one of {", ".join(allowed)}, not {getattr(self, part)!r}')

    @property
    def provider(self):
        return self.name.partition('/')[0]

    def __repr__(self):
        changed = [f'{key}={getattr(self, key)!r}' for key in ('effort', 'tier', 'thinking')
                   if getattr(self, key) != getattr(type(self), key)]
        return f'Model({", ".join([repr(self.name), *changed])})'


@dataclass(frozen=True)
class Effect:
    """Something a node did to the world, or in a rehearsal would have done."""
    kind: str   # paste, type, copy, speak, log, notify, command
    text: str
    node: str | None = None
    detail: dict = field(default_factory=dict)


class NotWired(RuntimeError):
    """This world cannot do that."""


class World:
    def complete(self, model, prompt, text):
        """The answer of a model to `text` under the instructions `prompt`."""
        raise NotWired('No model can be asked here')

    def decide(self, model, question, text, options):
        """Exactly one of `options`."""
        raise NotWired('No model can be asked here')

    def score(self, model, question, text):
        """A number from 0 to 1."""
        raise NotWired('No model can be asked here')

    def act(self, kind, text, **detail):
        raise NotWired(f'Cannot {kind} here')


FILLERS = re.compile(r'\b(?:u+m+|u+h+|e+r+m*|h+m+|you know|i mean|sort of|kind of)\b[,.]?\s*', re.I)
_CUES = {
    'command': r'^(?:open|close|run|launch|start|stop|switch|mute|play|search|delete|send|number one)\b',
    'question': r'\?\s*$|^(?:what|why|how|when|where|who|which|is|are|can|could|do|does|should)\b',
    'note': r'^(?:note|remind|remember|todo|to do|don\'t forget)\b',
}
_BY_LENGTH = ({'short', 'easy', 'simple', 'quick'}, {'long', 'hard', 'complex', 'difficult'})


def rehearsed_rewrite(text):
    """What a cleanup model is pretended to answer: fillers and doubled words gone, sentences marked."""
    text = FILLERS.sub('', text)
    text = re.sub(r'\b(\w+)(?:\s+\1\b)+', r'\1', text, flags=re.I)
    text = ' '.join(text.split())
    text = re.sub(r'(^|[.!?]\s+)([a-z])', lambda m: m.group(1) + m.group(2).upper(), text)
    return text if not text or text[-1] in '.!?' else text + '.'


def rehearsed_choice(text, options):
    """A stand-in for a decision model. It only looks at how the text begins, ends and how long it is."""
    said = text.strip().lower()
    for option in options:
        cue = _CUES.get(option.lower())
        if cue and re.search(cue, said):
            return option
    short, long = _BY_LENGTH
    for option in options:
        if option.lower() in (long if len(said.split()) >= 12 else short):
            return option
    plain = [option for option in options if option.lower() not in _CUES]
    return (plain or list(options))[0]


class Rehearsal(World):
    """Nothing leaves the program. Models are stand-ins that wait as long as the real one might, and
    every paste, word spoken or line logged is only written down in `effects`."""

    def __init__(self, speed=1.0, answers=None):
        self.speed = speed
        self.answers = dict(answers or {})  # Name of a judge or score node -> the answer it must give.
        self.effects = []

    def _wait(self, model):
        from .running import pause
        pace, patience = MODELS.get(model.name, ('', 1.0))[1], EFFORT.get(model.effort, 1.0)
        pause(pace * patience * (1.5 if model.thinking else 1) * self.speed)

    def _forced(self):
        from .running import now
        return self.answers.get(now().name)

    def complete(self, model, prompt, text):
        self._wait(model)
        return rehearsed_rewrite(text)

    def decide(self, model, question, text, options):
        self._wait(model)
        forced = self._forced()
        return forced if forced in options else rehearsed_choice(text, options)

    def score(self, model, question, text):
        self._wait(model)
        forced = self._forced()
        if isinstance(forced, (int, float)):
            return float(forced)
        words = max(1, len(text.split()))
        return round(max(0.0, 1 - 3 * len(FILLERS.findall(text)) / words), 2)

    def act(self, kind, text, **detail):
        from .running import now
        current = now()
        effect = Effect(kind, text, current.name, detail)
        self.effects.append(effect)
        current.report('effect', effect)


class Stage(World):
    """A graph run as one step of the dictation service as it is today: what the graph pastes is
    written to standard output, and the service delivers it in the order of the recordings."""

    def __init__(self, out=None, err=None):
        self.out, self.err = out or sys.stdout, err or sys.stderr
        self.pasted = False

    def act(self, kind, text, **detail):
        if kind in ('paste', 'type'):
            if self.pasted:
                raise NotWired('As a step of the service, a graph can deliver its text once')
            self.pasted = True
            self.out.write(text)
        elif kind == 'log':
            with open(detail['path'], 'a', encoding='utf-8') as file:
                file.write(text + '\n')
        else:
            raise NotWired(f'Run as a step of the service, a graph cannot {kind} yet')
