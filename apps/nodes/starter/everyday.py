from gruve import *


@node
def everyday(said):
    """A quick model corrects what you said. If it takes too long, your own words go instead."""
    return (
        named := swap(said, words='jason: JSON, pie test: pytest'),
        answer := ask(named, rules=Text('prompts/cleanup.md')),
        in_time := within(answer, seconds=4),
        paste(prefer(in_time, named)),
    )[-1]
