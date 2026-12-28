def name_the_winner(envelope):
    """An envelope knows where it has been. Here that is kept as `winner`.

    `envelope.origin` is the node that made it, `envelope.trail` every node before that,
    and `envelope["model"]` is what rewrite added.
    """
    return envelope.with_(winner=envelope.origin)
