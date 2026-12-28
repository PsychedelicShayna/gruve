"""Clean up what was said with one model, and paste it.

The prompt is system-prompt.md one folder up, so every post-processor shares it.
Put a file with that name beside this graph to give this one its own.
"""

(
    words   := heard | tidy,
    cleaned := words | rewrite(Model("anthropic/claude-haiku-5-5", effort="low"), asset("system-prompt.md")),
    ready   := prefer(cleaned, words) | no_trailing_space,
    pasted  := ready | paste,
)

# layout: heard=40,150 words=250,134 cleaned=470,60 ready=830,134 pasted=1090,134
