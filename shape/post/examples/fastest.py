"""Ask two models at once and paste the first answer. The other one is cancelled.

One edge can feed many nodes: `words` is used three times. Where the answers meet, the gate
`race` lets the first one through. If both fail, `prefer` falls back on the words as heard.
"""

def name_the_winner(envelope):
    """An envelope knows where it has been: `envelope.origin` is the node that made it."""
    return envelope.with_(winner=envelope.origin)


(
    words := heard | tidy,
    haiku := words | rewrite(Model("anthropic/claude-haiku-5-5")),
    luna  := words | rewrite(Model("openai/gpt-6-luna")),
    quick := race(haiku, luna) | name_the_winner,
    final := prefer(quick, words) | paste,
)

# layout: heard=40,190 words=230,174 haiku=420,80 luna=420,268 quick=730,174 final=960,174
