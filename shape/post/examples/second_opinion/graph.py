"""Two models rewrite, a third scores both, and the better one is pasted if it is good enough.

`gather` waits for every edge and gives the node all of them as `envelope.parts`.
`when` lets an envelope pass or gives Nothing. After a Nothing no node runs,
so `prefer` takes the words as they were heard instead.
"""

(
    words  := heard | tidy,
    haiku  := words | rewrite(Model("anthropic/claude-haiku-5-5")),
    luna   := words | rewrite(Model("openai/gpt-6-luna")),
    one    := haiku | score("Is this clean, complete prose?"),
    two    := luna | score("Is this clean, complete prose?"),
    chosen := gather(one, two) | best,
    good   := chosen | when(lambda envelope: envelope["score"] >= 0.8),
    final  := prefer(good, words) | paste,
)

# layout: heard=40,190 words=250,174 haiku=490,60 luna=490,300 one=850,60 two=850,300 chosen=1130,174 good=1370,174 final=1620,174
