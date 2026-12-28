"""Clean up what was said with one model, and paste it.

If the model fails or is too slow to be wanted, `prefer` takes the tidied words instead,
so something is always pasted.
"""

def no_trailing_space(text):
    """A function of this file. Its first parameter is called `text`, so it gets the text."""
    return text.rstrip()


(
    words   := heard | tidy,
    cleaned := words | rewrite(Model("anthropic/claude-haiku-5-5")),
    ready   := prefer(cleaned, words) | no_trailing_space,
    pasted  := ready | paste,
)

# layout: heard=40,134 words=230,134 cleaned=420,50 ready=740,134 pasted=970,134
