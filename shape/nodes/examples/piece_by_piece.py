import re

from gruve import *


@node
def sentences(said: str):
    """Pass on each sentence as a value of its own."""
    yield from filter(None, map(str.strip, re.split(r'(?<=[.!?])\s+', said)))


@node
def polish(said):
    """One piece at a time: names first, then a quick model."""
    return (
        named := swap(said),
        answer := ask(named, 'Fix punctuation and slips of the tongue. Answer only with the sentence.'),
        prefer(answer, named),
    )[-1]


@node
def piece_by_piece(said):
    """A long dictation takes as long as its longest sentence, because all of them are polished at once."""
    return (
        pieces := sentences(said),
        polished := polish(each(pieces)),
        # every puts them back in the order you said them
        whole := join(every(polished), between=' '),
        paste(whole),
    )[-1]
