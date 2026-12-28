"""One node that does everything itself.

This is allowed: a post-processor can be a single function, and what happens to the
text is its own business. It is harder to change, to reuse and to watch than small nodes.
"""


def everything(envelope):
    text = " ".join(envelope.text.split())
    if not text:
        return Nothing("nothing was said")
    if text.lower().startswith("note "):
        return log(envelope.with_(text[5:]), "~/notes.txt")
    return paste(rewrite(envelope.with_(text)))


(
    done := heard | everything,
)

# layout: heard=40,120 done=300,104
