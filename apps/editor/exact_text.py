"""A text that comes back exactly as it was, although Vim and Qt both think in lines.

Kept: CRLF, a missing final newline, and the few characters that Qt would turn into something
else. Those are shown as a picture of themselves. A text that is not text is refused.
"""
import re

# Qt ends a row at the first three and uses the next two itself. Then comes one that stands for an image.
# At the start of a text, the last two tell the order of its bytes, so Qt leaves them out there.
PICTURES = {
    '\r': '␍', '\u2028': '␤', '\u2029': '␊', '\ufdd0': '␂', '\ufdd1': '␃', '\ufffc': '␚', '\ufeff': '␢', '\ufffe': '␥',
}
SPECIAL = re.compile(f'[{"".join(PICTURES)}]')
SPARE = range(0xe000, 0xf8ff)  # Private characters, for a text that also contains the pictures.
LONGEST_LINE = 100_000  # Laying out a longer one holds up the window.


def clean(text):
    """Text from elsewhere, such as the clipboard, without the parts that are not text."""
    return text.replace('\0', '').encode(errors='ignore').decode()


class ExactText:
    """How one text is cut into lines, shown and put back together."""

    def __init__(self, text=''):
        if '\0' in text:
            raise ValueError('This is not text: it contains a NUL character.')
        try:
            text.encode()
        except UnicodeEncodeError:
            raise ValueError('This is not text: it contains half a character.') from None
        self.newline = '\r\n' if '\r\n' in text and not re.search(r'(?<!\r)\n', text) else '\n'
        self.lines = text.split(self.newline)
        if any(len(line) > LONGEST_LINE for line in self.lines):
            raise ValueError(f'A line is longer than {LONGEST_LINE:,} characters.')
        # An empty text does not say whether it wants a final newline. Once it is written in, it gets one.
        self.ends = self.lines[-1] == '' if text else None
        if self.ends:
            self.lines.pop()
        self.pictures = {}

    def join(self, lines):
        """The whole text again, from lines that may have changed."""
        if lines == [''] != self.lines:
            return ''  # Everything was deleted, so there is no line left to end.
        text = self.newline.join(lines)
        return text + self.newline if self.ends or (self.ends is None and text) else text

    def show(self, text):
        """The same text with nothing in it that Qt would change. It has the same length."""
        for special in set(SPECIAL.findall(text)):
            if special not in self.pictures:
                used = {*text, *self.pictures.values(), *''.join(self.lines)}
                choices = (PICTURES[special], *map(chr, SPARE))
                self.pictures[special] = next(char for char in choices if char not in used)
        return text.translate(str.maketrans(self.pictures)) if self.pictures else text

    def restore(self, shown):
        """What a line on screen stands for."""
        if not self.pictures:
            return shown
        return shown.translate(str.maketrans({picture: special for special, picture in self.pictures.items()}))


def find_flaw(lines):
    """Why these lines cannot be shown or saved, or an empty string."""
    for line in lines:
        if len(line) > LONGEST_LINE:
            return 'A line became too long to show, so the change was taken back.'
        if '\n' in line or re.search('[\ud800-\udfff]', line):
            return 'That is not a character that text can hold, so the change was taken back.'
    return ''
