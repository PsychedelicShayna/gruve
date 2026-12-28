"""Small things to do with words. None of them needs a model."""
from __future__ import annotations

import re

from .running import attempt, find_world, node, note, Ticket

FILLERS = re.compile(r'\b(?:u+m+|u+h+|erm+|you know|I mean|basically|like,)\s*,?\s*', re.I)
TWICE = re.compile(r"\b([\w']+)((?:[ ,]+\1\b)+)", re.I)


@node(makes='trimmed')
def trim(said: str):
    """Take off spaces and line breaks at both ends, and make several spaces one."""
    return re.sub(r'[ \t]+', ' ', said).strip()


@node(makes='replaced')
def replace(said: str, old: str = '', new: str = ''):
    """Put `new` wherever `old` stands. Capitals count."""
    return said.replace(old, new) if old else said


@node(makes='swapped')
def swap(said: str, words: str = 'cash: cache, jason: JSON'):
    """Correct names that are often heard wrong, as `heard: meant` with commas between them."""
    pairs = [pair.split(':', 1) for pair in words.split(',') if ':' in pair]
    for heard, meant in pairs:
        said = re.sub(rf'\b{re.escape(heard.strip())}\b', meant.strip().replace('\\', r'\\'), said, flags=re.I)
    return said


@node(makes='without_stumbles')
def unstumble(said: str):
    """Leave out um, uh, and words that were said twice in a row."""
    said = TWICE.sub(r'\1', FILLERS.sub('', said)).strip(' ,\n')
    said = re.sub(r'\s+', ' ', said)
    said = re.sub(r'(^|[.!?]\s+)(\w)', lambda found: found[1] + found[2].upper(), said)
    said = re.sub(r'\bi\b', 'I', said)
    return said if not said or said[-1] in '.!?…' else f'{said}.'


@node(makes='framed')
def around(said: str, before: str = '', after: str = ''):
    """Put something before and after the words."""
    return f'{before}{said}{after}'


@node(makes='joined')
def join(said: tuple, between: str = '\n\n'):
    """Make one text of several. Wire them in under the rule `every`."""
    return between.join(map(str, said)) if isinstance(said, tuple) else said


@node(makes='lines')
def split(said: str):
    """Pass on each line as a value of its own, one after another."""
    yield from filter(None, map(str.strip, said.splitlines()))


@node(makes='kept')
def only_if(said: str, contains: str = ''):
    """Pass the words on only if this is in them. Otherwise nothing goes on."""
    return said if contains.lower() in said.lower() else None


@node(makes='printed')
def command(said: str, run: str = 'sort'):
    """Give the words to a program, and pass on what it prints. Any line that works in a shell.

    The words are its input, as in `echo "…" | sort`. It runs in your folder. If it prints nothing,
    nothing goes on, and if it fails, this node fails with what it complained about.
    """
    ticket = attempt.get().ticket if attempt.get() else Ticket()
    made, facts = find_world().command(run, str(said), ticket)
    note(program=run, **facts)
    return made or None
