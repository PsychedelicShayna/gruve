"""Ask three models at once and paste the first answer. The other two are cancelled.

One edge can feed many nodes: `words` is used three times. Where the three answers meet,
the gate `race` lets the first one through. If all three fail, `prefer` falls back on
the words as they were heard.
"""

(
    words := heard | tidy,
    haiku := words | rewrite(Model("anthropic/claude-haiku-5-5")),
    luna  := words | rewrite(Model("openai/gpt-6-luna")),
    grok  := words | rewrite(Model("xai/grok-4.3")),
    quick := race(haiku, luna, grok) | name_the_winner,
    final := prefer(quick, words) | paste,
)

# layout: heard=40,190 words=250,174 haiku=490,40 luna=490,174 grok=490,308 quick=850,174 final=1130,174
