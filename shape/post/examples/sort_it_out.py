"""Decide what was said, and do something different with each kind.

`judge` has one output for each answer. Prose is cleaned up and pasted. A command is
shown, not pasted. A note loses its first word and goes into a file.
"""

def without_first_word(text):
    """ "note buy milk" becomes "buy milk". If only one word was said there is no note."""
    rest = text.split(None, 1)[1:]
    return rest[0] if rest else None


(
    kind   := heard | judge("What is this?", ("prose", "command", "note")),
    prose  := kind.prose | rewrite(Model("openai/gpt-6-luna")),
    pasted := prose | paste,
    order  := kind.command | notify("Command"),
    note   := kind.note | without_first_word,
    kept   := note | log("~/notes.txt"),
    told   := kept | notify("Noted"),
)

# layout: heard=40,150 kind=230,150 prose=570,50 pasted=860,50 order=570,180 note=570,320 kept=860,320 told=1090,320
