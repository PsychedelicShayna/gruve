from gruve import *


@node
def two_drafts(said):
    """Two models write at the same time, and a third picks the better one."""
    return (
        quick := ask(said, model=Model('gpt-6-luna')),
        careful := ask(said, model=Model('claude-sonnet-5-6', effort='medium')),
        best := pick(every(quick, careful), question='Which one keeps the meaning and reads better?'),
        best,
    )[-1]


@node(out=('short', 'long'))
def length(said: str):
    """Short words need no second opinion."""
    return Out(short=said) if len(said.split()) < 12 else Out(long=said)


@node
def second_opinion(said):
    """Short words go as they are. Long ones are written twice and judged. A circuit in a circuit."""
    return (
        size := length(said),
        tidied := unstumble(size.short),
        chosen := two_drafts(size.long),
        paste(first(tidied, chosen)),
        # both drafts would be lost without this
        append(chosen, file='what-was-chosen.md'),
    )[-1]
