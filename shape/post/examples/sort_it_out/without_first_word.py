def without_first_word(text):
    """ "note buy milk" becomes "buy milk". If only one word was said there is no note."""
    rest = text.split(None, 1)[1:]
    return rest[0] if rest else None
