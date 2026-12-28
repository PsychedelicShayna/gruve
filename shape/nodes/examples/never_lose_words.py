from gruve import *


@node
def never_lose_words(said):
    """A model gets four seconds. After that, or if it fails, your own words go."""
    return (
        named := swap(said, words='cash: cache, jason: JSON, pie test: pytest'),
        answer := ask(named, rules=Text('gruve/examples/cleanup.md')),
        in_time := within(answer, seconds=4),
        # named only gets its turn if nothing came in time
        paste(prefer(in_time, named)),
    )[-1]
