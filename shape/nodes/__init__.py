"""What `from gruve import *` gives you. Everything here can stand on the canvas or be called in code."""
from functools import partial, reduce
from itertools import accumulate, chain, islice, takewhile

from .acts import append, copy, paste, show, speak, type_out
from .envelope import Envelope, Out
from .models import Model, Text, ask, choose, matches, pick, weigh
from .rules import each, every, first, prefer, queue, within
from .running import act, node, note, pause, rule
from .words import around, join, only_if, replace, split, swap, trim, unstumble


def compose(*functions):
    """Several functions as one: compose(f, g)(x) is f(g(x))."""
    return lambda value: reduce(lambda given, function: function(given), reversed(functions), value)


__all__ = [
    'node', 'Envelope', 'Out', 'Model', 'Text',
    'ask', 'pick', 'choose', 'matches', 'weigh',
    'first', 'prefer', 'every', 'queue', 'each', 'within',
    'trim', 'replace', 'swap', 'unstumble', 'around', 'join', 'split', 'only_if',
    'paste', 'type_out', 'copy', 'append', 'speak', 'show',
    'pause', 'note', 'act', 'rule',
    'compose', 'partial', 'reduce', 'accumulate', 'chain', 'islice', 'takewhile',
]
