"""The world a graph acts in: the models it can ask and the things it can do with text.

Nodes never paste, run a program or call a provider themselves. They ask the world of the run. So
the same graph can be tested, where models are stand-ins and nothing leaves the program, and used
for real, where what it pastes is handed to whoever started it.
"""
from dataclasses import dataclass, field
import io
from pathlib import Path
import re
import shlex
import subprocess
import time

# What can be chosen for a Model: the names GRUVE can ask, and for a test how long each one is
# pretended to take.
MODELS = {
    'openai/gpt-6-luna': ('Fast. Cleans up speech, and decides for judge and score.', 0.55),
    'anthropic/claude-haiku-5-5': ('Fast. Cleans up speech.', 0.8),
    'openai/gpt-6.1-terra': ('Mid-size.', 1.4),
    'anthropic/claude-sonnet-5-6': ('Mid-size.', 1.7),
    'openai/gpt-6.3-astra': ('Large. Slow for dictation.', 2.6),
    'anthropic/claude-opus-5-6': ('Large. Slow for dictation.', 3.2),
    'openrouter/typesafe/jev-1.16': ('Decides for judge and score. It does not rewrite.', 0.35),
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

    CHOICES = {'name': tuple(MODELS), 'effort': tuple(EFFORT), 'tier': ('priority', 'default', 'flex')}

    def __post_init__(self):
        for part, allowed in self.CHOICES.items():
            if part != 'name' and getattr(self, part) not in allowed:
                raise ValueError(f'Model {part} is one of {", ".join(allowed)}, not {getattr(self, part)!r}')

    @property
    def provider(self):
        return self.name.partition('/')[0]

    @property
    def id(self):
        """The name the provider knows the model by."""
        return self.name.partition('/')[2]

    def __repr__(self):
        changed = [f'{key}={getattr(self, key)!r}' for key in ('effort', 'tier', 'thinking')
                   if getattr(self, key) != getattr(type(self), key)]
        return f'Model({", ".join([repr(self.name), *changed])})'


@dataclass(frozen=True)
class Effect:
    """Something a node did to the world, or in a test would have done."""
    kind: str   # paste, log, notify, command
    text: str
    node: str | None = None
    detail: dict = field(default_factory=dict)
    done: bool = False   # Whether it happened, or was only written down.


class NotWired(RuntimeError):
    """This world cannot do that."""


class World:
    real = False   # Whether what a node does here happens.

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
    """A test. Nothing leaves the program: models are stand-ins that wait about as long as the real
    one might, and every paste, logged line and command is only written down in `effects`."""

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


def argv_of(words):
    """The program and its arguments. One string is split as a shell would: "fmt -w 72"."""
    words = shlex.split(words[0]) if len(words) == 1 and isinstance(words[0], str) else [str(word) for word in words]
    if not words:
        raise ValueError('Say which program: through("fmt", "-w", "72")')
    return words


def program(argv, text, limit=60):
    """Run a program of this machine with `text` on its standard input, and give what it prints.

    It is stopped if the node that runs it is cancelled, and fails the node if it does not end well.
    """
    from .running import Cancelled, cancelled
    try:
        process = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   text=True, encoding='utf-8')
    except OSError as error:
        raise RuntimeError(f'{argv[0]}: {error.strerror or error}') from None
    started, given = time.monotonic(), text
    while True:
        try:
            printed, complaint = process.communicate(given, timeout=0.05)
            break
        except subprocess.TimeoutExpired:
            given = None   # It has the text already. Asking again only waits.
            late = time.monotonic() - started > limit
            if late or cancelled():
                process.kill()
                process.communicate()
                if late:
                    raise RuntimeError(f'{argv[0]} did not end within {limit} seconds') from None
                raise Cancelled() from None
    if process.returncode:
        said = ' '.join(complaint.split())[-300:]
        raise RuntimeError(f'{argv[0]} ended with {process.returncode}' + (f': {said}' if said else ''))
    return printed


def _gruve_models():
    """The model client of the GRUVE this runs in, or NotWired if that GRUVE has none."""
    try:
        from importlib import import_module
        return import_module('gruve.post.models')
    except ImportError:
        raise NotWired('This GRUVE has no way to ask a model yet. In dictation the post-processor asks the model '
                       'through GRUVE itself: "Use" says how.') from None


def _answer_of(request):
    """Wait for a request to GRUVE's model client, and give it up once its answer is not wanted any more.

    The loser of a race is cancelled while its model still writes. Without this the run, and with it
    the paste in dictation, would wait for that answer all the same.
    """
    import asyncio
    from .running import Cancelled, now
    current = now()

    async def watched():
        asked = asyncio.ensure_future(request)
        while not asked.done():
            if current.cancelled:
                asked.cancel()
                await asyncio.wait({asked})   # The request closes what it had open.
                raise Cancelled
            await asyncio.wait({asked}, timeout=0.02)
        return asked.result()
    return asyncio.run(watched())


class Live(World):
    """For real. What the graph pastes is written to `out`, for whoever started the run to deliver:
    a shell, or GRUVE dictation, which pastes it in the order of the recordings. Lines are logged,
    programs run, and models are asked through the GRUVE this runs in, with the keys it has."""
    real = True

    def __init__(self, out=None):
        self.out = out if out is not None else io.StringIO()
        self.effects = []

    @property
    def pasted(self):
        """Everything pasted in this run, or None if nothing was."""
        texts = [effect.text for effect in self.effects if effect.kind == 'paste']
        return ''.join(texts) if texts else None

    def _daily(self, model):
        models = _gruve_models()
        tier = 'default' if model.provider == 'anthropic' else model.tier
        return models, models.Model(model.provider, model.id, effort=model.effort, tier=tier,
                                    thinking='adaptive' if model.thinking else 'disabled')

    def complete(self, model, prompt, text):
        models, chosen = self._daily(model)
        return _answer_of(models.ask(chosen, text, instructions=prompt))

    def decide(self, model, question, text, options):
        from importlib import import_module
        try:
            decide = import_module('gruve.shape.decisions').decide
        except ImportError:
            raise NotWired('This GRUVE has no way to ask a decision model yet') from None
        return decide(model.provider, question, text, list(options))

    def score(self, model, question, text):
        models, chosen = self._daily(model)
        return _answer_of(models.score(chosen, text, answer=question))['answer']

    def act(self, kind, text, **detail):
        from .running import now
        if kind == 'paste':
            self.out.write(text)
            self.out.flush()
        elif kind == 'log':
            with open(Path(detail['path']).expanduser(), 'a', encoding='utf-8') as file:
                file.write(text + '\n')
        elif kind == 'notify':
            program(['notify-send', '--', detail.get('title') or 'GRUVE', text], '')
        elif kind == 'command':
            program(detail['argv'], text)
        else:
            raise NotWired(f'Cannot {kind} here')
        current = now()
        effect = Effect(kind, text, current.name, detail, done=True)
        self.effects.append(effect)
        current.report('effect', effect)
