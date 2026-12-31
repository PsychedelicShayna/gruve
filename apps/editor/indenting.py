"""Indentation while someone types without Vim keys. With them, Neovim takes care of it."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QTextCursor

from .languages import LANGUAGES

DEEPER = ':', '(', '[', '{'  # After a line of code that ends in one of these comes a deeper one.


def measure_indent(text):
    return len(text) - len(text.lstrip(' '))


class Indenter:
    """Takes Tab, Shift+Tab, Enter and Backspace where they are about indentation."""

    def __init__(self, surface):
        self.surface = surface
        self.language = LANGUAGES['text']

    def _find_before(self):
        """The text of the line up to the caret."""
        cursor = self.surface.textCursor()
        cursor.setPosition(cursor.selectionStart())
        cursor.movePosition(QTextCursor.StartOfBlock, QTextCursor.KeepAnchor)
        return cursor.selectedText()

    def _find_blocks(self):
        """The lines that the selection touches."""
        cursor, document = self.surface.textCursor(), self.surface.document()
        block, last = (document.findBlock(place) for place in (cursor.selectionStart(), cursor.selectionEnd()))
        blocks = [block]
        while block != last:
            block = block.next()
            blocks.append(block)
        if len(blocks) > 1 and cursor.selectionEnd() == last.position():
            blocks.pop()  # Nothing of that line is selected.
        return blocks

    def _shift(self, change):
        """Give each line that is selected another indentation, as one step to undo."""
        cursor = QTextCursor(self.surface.document())
        cursor.beginEditBlock()
        for block in self._find_blocks():
            old = measure_indent(block.text())
            new = max(old + change, 0) if block.text() else 0
            cursor.setPosition(block.position())
            cursor.setPosition(block.position() + max(old - new, 0), QTextCursor.KeepAnchor)
            cursor.insertText(' ' * max(new - old, 0))
        cursor.endEditBlock()

    def _indent(self):
        size = self.language.indent
        if len(self._find_blocks()) > 1:
            self._shift(size)
        else:
            self.surface.insertPlainText(' ' * (size - len(self._find_before()) % size))

    def _unindent(self):
        self._shift(-self.language.indent)

    def _break_line(self):
        before = self._find_before()
        depth = before[:len(before) - len(before.lstrip())]
        if not self.language.wrap and before.rstrip().endswith(DEEPER):
            depth += ' ' * self.language.indent
        self.surface.insertPlainText('\n' + depth)
        self.surface.ensureCursorVisible()

    def _go_back(self):
        """Backspace in the indentation removes one level."""
        cursor, depth = self.surface.textCursor(), len(self._find_before())
        cursor.setPosition(cursor.position() - ((depth - 1) % self.language.indent + 1), QTextCursor.KeepAnchor)
        cursor.removeSelectedText()

    def _find_action(self, event):
        if self.surface.hands or self.surface.isReadOnly():
            return None
        key, held = event.key(), event.modifiers() & ~Qt.KeypadModifier
        if key == Qt.Key_Backtab:
            return self._unindent
        if key in (Qt.Key_Return, Qt.Key_Enter) and held in (Qt.NoModifier, Qt.ShiftModifier):
            return self._break_line
        if held:
            return None
        if key == Qt.Key_Backspace and not self.surface.textCursor().hasSelection():
            before = self._find_before()
            return self._go_back if before and not before.strip(' ') else None
        return self._indent if key == Qt.Key_Tab else None

    def wants(self, event):
        return bool(self._find_action(event))

    def press(self, event):
        self._find_action(event)()
