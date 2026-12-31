"""Colors for Python on a computer without Neovim, from Python's own tokenizer.

It works in slices of a few milliseconds, so a long text does not hold up the window.
"""
import keyword
import time
import tokenize

from PySide6.QtCore import QObject, QTimer

PAUSE = 120    # Milliseconds without a change before the text is colored again.
SLICE = .004   # Seconds
KINDS = {tokenize.COMMENT: 'comment', tokenize.NUMBER: 'number'}
CONSTANTS = {'True', 'False', 'None'}


def find_kind(token):
    """What to color a token as, or None."""
    if token.type == tokenize.NAME and keyword.iskeyword(token.string):
        return 'constant' if token.string in CONSTANTS else 'keyword'
    return 'string' if 'STRING' in tokenize.tok_name[token.type] else KINDS.get(token.type)


class TokenColors(QObject):
    def __init__(self, text, syntax):
        super().__init__(text)
        self.text, self.syntax = text, syntax
        self.is_on = False
        self.tokens, self.spans = iter(()), []
        self.painted = 0  # Rows above this one have their colors.
        self.pause = QTimer(self, singleShot=True, interval=PAUSE)
        self.pause.timeout.connect(self._begin)
        self.slice = QTimer(self, singleShot=True, interval=0)
        self.slice.timeout.connect(self._go_on)
        text.changed.connect(self._wait)

    def turn(self, on):
        self.is_on = on
        self.pause.stop()
        self.slice.stop()
        if on:
            self._begin()

    def _wait(self, *_):
        self.slice.stop()
        if self.is_on:
            self.pause.start()

    def _begin(self):
        lines = iter([line + '\n' for line in self.text.lines])
        self.tokens = tokenize.generate_tokens(lambda: next(lines, ''))
        self.spans, self.painted = [], 0
        self._go_on()

    def _note(self, token, kind):
        (row, start), (end_row, end) = token.start, token.end
        first, last = self.text.lines[row - 1], self.text.lines[end_row - 1]
        self.spans.append((row - 1, len(first[:start].encode()), end_row - 1, len(last[:end].encode()), kind))

    def _go_on(self):
        until, row = time.perf_counter() + SLICE, self.painted
        try:
            for token in self.tokens:
                row = token.end[0] - 1  # Every row above it is complete.
                if kind := find_kind(token):
                    self._note(token, kind)
                if time.perf_counter() > until:
                    self.slice.start()
                    break
        except (tokenize.TokenError, SyntaxError):
            pass  # A half-written line. What comes after it keeps the colors that it had.
        self.syntax.paint(self.painted, row, self.spans)
        self.painted = row
        self.spans = [span for span in self.spans if span[2] >= row]
