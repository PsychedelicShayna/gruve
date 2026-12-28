def no_trailing_space(text):
    """A node of this post-processor only: it lives in its folder.

    Its first parameter is called `text`, so it gets the text and gives text back.
    """
    return text.rstrip()
