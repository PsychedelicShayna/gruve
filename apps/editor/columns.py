"""Convert between the columns of Neovim, which counts UTF-8 bytes, and those of Qt, which counts UTF-16 units."""


def measure(text):
    """How many columns it takes in Qt."""
    return len(text) if text.isascii() else len(text.encode('utf-16-le')) // 2


def to_column(line, byte):
    """Where a byte of the line stands in Qt. A place inside a character moves to its start."""
    return byte if line.isascii() else measure(line.encode()[:byte].decode(errors='ignore'))


def to_byte(line, column):
    if line.isascii():
        return column
    return len(line.encode('utf-16-le')[:2 * column].decode('utf-16-le', 'ignore').encode())
