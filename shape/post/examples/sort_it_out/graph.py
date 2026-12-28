"""Decide what was said, and do something different with each kind.

`judge` has one output for each answer. Prose is cleaned up by the post-processor
`fastest`, placed here as a single node. A command is shown, not pasted. A note goes
into a file, and is also said back. Nothing is pasted unless the envelope takes the first road.
"""

(
    kind   := heard | judge("What is this?", ("prose", "command", "note")),
    prose  := kind.prose | fastest,
    order  := kind.command | notify("Command"),
    note   := kind.note | without_first_word,
    kept   := note | log("~/notes.txt"),
    reply  := note | prefix("Noted: "),
    spoken := reply | speak,
)

# layout: heard=40,190 kind=230,150 prose=570,50 order=570,180 note=570,320 kept=830,260 reply=830,390 spoken=1060,390
