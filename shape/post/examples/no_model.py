"""Tidy what was said without asking anyone: plain Python and one program of this machine.

Nothing here needs a model or a key, so it does the same in a test and for real.
`through` sends the text through a program and goes on with what it prints.
"""

def fix_names(text):
    """Your own corrections. A function written here is a node of this file."""
    for wrong, right in (("groove", "GRUVE"), ("pie side", "PySide")):
        text = text.replace(wrong, right)
    return text


(
    plain   := heard | strip_fillers,
    prose   := plain | sentences,
    named   := prose | fix_names,
    wrapped := named | through("fmt", "-w", "72"),
    pasted  := wrapped | paste,
)

# layout: heard=40,150 plain=230,134 prose=430,134 named=630,134 wrapped=830,134 pasted=1080,134
