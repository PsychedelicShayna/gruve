"""The text as lines, and the Qt document that shows them. A change to one is made to the other."""
from PySide6.QtCore import QObject, Signal
from PySide6.QtGui import QTextCursor

from .columns import measure
from .exact_text import ExactText


def count_shared(first, second):
    """How many characters two texts have in common at the start."""
    low, high = 0, min(len(first), len(second))
    while low < high:
        middle = (low + high + 1) // 2
        if first[low:middle] == second[low:middle]:
            low = middle
        else:
            high = middle - 1
    return low


def find_difference(old, new):
    """The part in which two texts differ, as its start, its end in the old one and its end in the new one."""
    start = count_shared(old, new)
    kept = count_shared(old[:start - 1 if start else None:-1], new[:start - 1 if start else None:-1])
    return start, len(old) - kept, len(new) - kept


class MirroredText(QObject):
    changed = Signal(int, object, int)  # From row first on, these lines became the rows up to new_end, whoever did it.
    changed_here = Signal(int, int, object)  # Qt did it: rows first to old_end became these lines.

    def __init__(self, document):
        super().__init__(document)
        self.document = document
        self.exact = ExactText()
        self.lines, self.saved = [''], ['']
        self.writing = False
        document.contentsChange.connect(self._take)

    @property
    def modified(self):
        return self.lines != self.saved

    def read(self):
        return self.exact.join(self.lines)

    def load(self, text):
        """Show another text. A text that cannot be kept exactly raises ValueError and changes nothing."""
        self.exact = ExactText(text)
        old, self.lines, self.saved = self.lines, list(self.exact.lines), list(self.exact.lines)
        self.writing = True
        try:
            self.document.setPlainText(self.exact.show('\n'.join(self.lines)))
        finally:
            self.writing = False
        self.changed.emit(0, old, len(self.lines))

    def write(self, first, old_end, new):
        """Put other lines in place of some rows.

        As few characters as possible are touched, so a screen reader reads out only what changed.
        """
        old = self.lines[first:old_end]
        if old == new:
            return
        # Every row is taken with the line break before it, or after it at the top of the text.
        if first:
            start = self.document.findBlockByNumber(first).position() - 1 if first < len(self.lines) \
                else self.document.characterCount() - 1
            before, after = (''.join('\n' + line for line in lines) for lines in (old, new))
        else:
            start = 0
            tail = '\n' if old_end < len(self.lines) else ''
            before, after = ('\n'.join(lines) + tail * bool(lines) for lines in (old, new))
        begin, old_stop, new_stop = find_difference(before, after)

        self.lines[first:old_end] = new
        cursor = QTextCursor(self.document)
        cursor.setPosition(start + measure(before[:begin]))
        cursor.setPosition(start + measure(before[:old_stop]), QTextCursor.KeepAnchor)
        self.writing = True
        try:
            cursor.insertText(self.exact.show(after[begin:new_stop]))
        finally:
            self.writing = False
        self.changed.emit(first, old, first + len(new))

    def _take(self, position, _, added):
        """Qt changed its document: someone typed without Vim keys, or a screen reader did."""
        if self.writing:
            return
        document = self.document
        first, last = document.findBlock(position), document.findBlock(position + added)
        row = first.blockNumber()
        new_end = last.blockNumber() + 1 if last.isValid() else document.blockCount()
        old_end = new_end + len(self.lines) - document.blockCount()

        new, block = [], first
        for _ in range(row, new_end):
            new.append(self.exact.restore(block.text()))
            block = block.next()
        # An input method's unfinished word is announced as a change too, but is not in the text.
        old = self.lines[row:old_end]
        if old != new:
            self.lines[row:old_end] = new
            self.changed.emit(row, old, new_end)
            self.changed_here.emit(row, old_end, new)

    def find_position(self, row, column):
        """Where a row and column are in the document, as near as they exist."""
        block = self.document.findBlockByNumber(min(max(row, 0), len(self.lines) - 1))
        return block.position() + min(max(column, 0), block.length() - 1)
