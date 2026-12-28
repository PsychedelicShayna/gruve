"""Everything a post-processor can use without importing it.

A file in a post-processor folder starts with all of these names. They are ordinary Python: the
editor lists them with this documentation and opens this file when you ask where one is defined.
"""
from functools import partial, reduce
import re
import sys

from .envelope import Envelope, Just, Nothing
from .running import cancelled, now, pause
from .wiring import each, first, gather, graph, node, outputs, prefer, queue, race
from .world import FILLERS, Model

CLEANUP = '''Rewrite the transcript of dictated speech as the speaker would have typed it.
Remove fillers, false starts and repeated words. Fix punctuation and capitals.
Keep the meaning, the wording and the language. Answer with the text only.'''


# Text. Each of these takes the text out of the envelope and puts its result back.

@node(kind='text')
def tidy(text):
    """Trim the ends and make every run of spaces and line breaks one space."""
    return ' '.join(text.split())


@node(kind='text')
def strip_fillers(text):
    """Remove um, uh, er, hmm, "you know", "I mean", "sort of" and "kind of"."""
    return ' '.join(FILLERS.sub('', text).split())


@node(kind='text')
def sentences(text):
    """Start each sentence with a capital and end the text with a full stop."""
    text = re.sub(r'(^|[.!?]\s+)([a-z])', lambda found: found.group(1) + found.group(2).upper(), text.strip())
    return text if not text or text[-1] in '.!?…' else text + '.'


@node(kind='text')
def replace(text, old, new):
    """Replace every `old` with `new`: replace("teh", "the")."""
    return text.replace(old, new)


@node(kind='text')
def prefix(text, before):
    """Put `before` in front of the text."""
    return before + text


@node(kind='text')
def suffix(text, after):
    """Put `after` behind the text."""
    return text + after


@node(kind='text')
def lower(text):
    """All in small letters."""
    return text.lower()


@node(kind='text')
def upper(text):
    """All in capitals."""
    return text.upper()


# Models.

@node(kind='model')
def rewrite(envelope, model=Model(), prompt=CLEANUP):
    """Have a model rewrite the text under `prompt`. The envelope then says which model did it.

    rewrite(Model("openai/gpt-6-luna"), asset("system-prompt.md"))
    """
    return envelope.with_(now().world.complete(model, str(prompt), envelope.text), model=model.name)


@node(kind='model')
def ask(envelope, question, model=Model()):
    """Put the answer of a model to `question` about the text in the envelope, as `answer`.
    The text stays as it is."""
    return envelope.with_(answer=now().world.complete(model, question, envelope.text), model=model.name)


# Decisions. These choose where an envelope goes, or whether it goes on at all.

@node(kind='decide', outputs=lambda question=None, options=(), *_, **__: tuple(options))
def judge(envelope, question, options, model=Model('openai/gpt-6-luna-decisions')):
    """Ask a decision model one question with a fixed set of answers. The node gets one output for
    each answer, and the envelope leaves through the one that was chosen, with it as `label`.

    kind := words | judge("What is this?", ("prose", "command", "note"))
    kind.command | notify
    """
    label = now().world.decide(model, question, envelope.text, tuple(options))
    return envelope.with_(label=label).to(label)


@node(kind='decide')
def score(envelope, question, model=Model('openai/gpt-6-luna-decisions')):
    """Ask a decision model for a number from 0 to 1 and add it to the envelope as `score`."""
    return envelope.with_(score=now().world.score(model, question, envelope.text))


@node(kind='decide')
def when(envelope, test):
    """Let the envelope pass if `test(envelope)` is true, else give Nothing.

    good := scored | when(lambda e: e["score"] >= 0.8)
    """
    return envelope if test(envelope) else Nothing('did not pass the test')


@node(kind='decide', outputs=('yes', 'no'))
def branch(envelope, test):
    """Send the envelope out of `yes` if `test(envelope)` is true, else out of `no`."""
    return envelope.to('yes' if test(envelope) else 'no')


@node(kind='decide')
def best(envelope, by=lambda part: part.get('score', 0)):
    """After a gather: go on with the part that `by` gives the highest number."""
    found = [part for part in envelope.parts if part.is_just]
    return max(found, key=by) if found else Nothing('nothing to choose from')


# What is done with the text. Each gives the envelope on unchanged, so more can follow.

def _act(kind, envelope, **detail):
    now().world.act(kind, envelope.text, **detail)
    return envelope


@node(kind='effect')
def paste(envelope):
    """Paste the text into the focused window."""
    return _act('paste', envelope)


@node(kind='effect')
def type_out(envelope):
    """Type the text into the focused window, key by key."""
    return _act('type', envelope)


@node(kind='effect')
def copy(envelope):
    """Put the text on the clipboard."""
    return _act('copy', envelope)


@node(kind='effect')
def speak(envelope, voice=None):
    """Say the text aloud."""
    return _act('speak', envelope, voice=voice)


@node(kind='effect')
def log(envelope, path):
    """Add the text as one line to the file at `path`."""
    return _act('log', envelope, path=str(path))


@node(kind='effect')
def notify(envelope, title='GRUVE'):
    """Show the text as a notification."""
    return _act('notify', envelope, title=title)


@node(kind='effect')
def command(envelope, *argv):
    """Run a program with the text on its standard input."""
    return _act('command', envelope, argv=list(argv))


# Small helpers.

@node
def same(envelope):
    """Give the envelope on as it is. Useful as a named point where edges meet."""
    return envelope


@node
def tap(envelope, look):
    """Call `look(envelope)` for its effect and give the envelope on as it is."""
    look(envelope)
    return envelope


def compose(*nodes):
    """One node from several, applied from right to left: compose(f, g) gives f(g(envelope))."""
    from .wiring import Node, as_node
    made = [as_node(n) for n in reversed(nodes)]

    def composed(envelope):
        return reduce(lambda carried, each_node: carried | each_node, made, envelope)
    composed.__name__ = '_'.join(n.name for n in reversed(made)) or 'same'
    composed.__doc__ = 'First ' + ', then '.join(n.name for n in made) + '.'
    return Node(composed)


def main(post_processor, argv=None):
    """Run a compiled post-processor: text on standard input, and what it pastes on standard output.

    --rehearse does nothing to the world and prints what every node gave instead.
    """
    from .running import run
    from .world import Rehearsal, Stage
    argv = sys.argv[1:] if argv is None else argv
    rehearse = '--rehearse' in argv
    said = sys.stdin.read()
    world = Rehearsal(speed=0) if rehearse else Stage()
    take = run(post_processor, Just(said), world)
    if rehearse:
        for name, step in take.steps.items():
            print(f'{name} := {step.outputs[-1] if step.outputs else step.state}')
        for effect in world.effects:
            print(f'would {effect.kind}: {effect.text!r}')
    failed = [step for step in take.steps.values() if step.state == 'failed']
    for step in failed:
        print(f'{step.name}: {step.outputs[-1].why}', file=sys.stderr)
    return 1 if failed else 0


# The order and the headings of the list in the editor.
GROUPS = (
    ('Envelope', 'What travels along an edge.', ('Just', 'Nothing', 'Envelope')),
    ('Edges that meet', 'What a node does when several edges bring envelopes.',
     ('each', 'queue', 'first', 'race', 'prefer', 'gather')),
    ('Text', 'Plain Python on the text.',
     ('tidy', 'strip_fillers', 'sentences', 'replace', 'prefix', 'suffix', 'lower', 'upper')),
    ('Models', 'Ask a model.', ('Model', 'rewrite', 'ask')),
    ('Decisions', 'Choose where an envelope goes.', ('judge', 'score', 'when', 'branch', 'best')),
    ('Doing something', 'What happens to the text in the end. The graph decides, nothing is added.',
     ('paste', 'type_out', 'copy', 'speak', 'log', 'notify', 'command')),
    ('Building', 'For writing nodes and graphs.',
     ('node', 'outputs', 'graph', 'compose', 'same', 'tap', 'asset', 'cancelled', 'pause', 'partial', 'reduce')),
)


def asset(name):
    """The text of a file beside the graph, or in a folder above it: asset("system-prompt.md").

    The nearest file with that name is used, so a prompt one folder up is shared by every
    post-processor below it, and a post-processor can have its own by putting one beside its graph.
    """
    raise RuntimeError('asset() is given to each file by the folder it is in')


__all__ = [name for _, _, names in GROUPS for name in names] + ['main', 'CLEANUP', 're']
