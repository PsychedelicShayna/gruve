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

# layout: heard=40,190 kind=250,150 prose=560,40 order=560,190 note=560,330 kept=860,270 reply=860,400 spoken=1120,400
