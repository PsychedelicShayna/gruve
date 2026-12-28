"""Finding text without Vim keys. With them, / and ? do it."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QHBoxLayout, QLabel, QLineEdit, QPushButton, QWidget

from .columns import measure

MOST = 1000


def find_all(lines, wanted):
    """Every place where the text occurs, as (row, start, end). Capitals only matter if there is one in it."""
    exact = wanted != wanted.lower()
    found = []
    for row, line in enumerate(lines if wanted else []):
        searched = line if exact or len(line.lower()) != len(line) else line.lower()
        at = searched.find(wanted)
        while at != -1 and len(found) < MOST:
            found.append((row, measure(line[:at]), measure(line[:at + len(wanted)])))
            at = searched.find(wanted, at + len(wanted))
    return found


class FindBar(QWidget):
    chosen = Signal(int, int, int)  # Select this row from one column to another.
    closed = Signal()

    def __init__(self, surface, palette):
        super().__init__()
        self.surface, self.found = surface, []
        self.setObjectName('find')
        self.setAttribute(Qt.WA_StyledBackground)
        self.field = QLineEdit()
        self.field.setPlaceholderText('Find')
        self.field.setAccessibleName('Find in this text')
        self.count = QLabel()
        back, on, close = (QPushButton(text) for text in ('Previous', 'Next', 'Close'))
        self.field.textChanged.connect(self._search)
        back.clicked.connect(lambda: self.go(-1))
        on.clicked.connect(lambda: self.go(1))
        close.clicked.connect(self.close_bar)
        surface.text.changed.connect(self._follow)

        row = QHBoxLayout(self)
        row.setContentsMargins(10, 4, 10, 4)
        row.addWidget(self.field, 1)
        for widget in (self.count, back, on, close):
            row.addWidget(widget)
        self.setStyleSheet(
            f'#find {{ background: {palette.panel}; border-top: 1px solid {palette.border}; }}'
            f'#find QLabel {{ background: transparent; color: {palette.muted}; }}')
        self.hide()

    def open_bar(self):
        chosen = self.surface.textCursor().selectedText()
        if chosen and '\u2029' not in chosen:
            self.field.setText(chosen)
        self.show()
        self.field.setFocus()
        self.field.selectAll()
        self._search()

    def close_bar(self):
        was_open = not self.isHidden()
        self.hide()
        self.found = []
        self.surface.set_matches([])
        if was_open:  # Or else the editor would take the keyboard from whoever has it.
            self.closed.emit()

    def _search(self, *_):
        self.found = find_all(self.surface.text.lines, self.field.text())
        self.surface.set_matches(self.found)
        self.count.setText(f'{len(self.found)}{"+" * (len(self.found) == MOST)} found' if self.field.text() else '')

    def _follow(self, *_):
        if self.isVisible():
            self._search()

    def go(self, step):
        """To the next match after the caret, or the one before it. It goes round at the ends."""
        if not self.found:
            return
        cursor, text = self.surface.textCursor(), self.surface.text
        here = cursor.selectionStart()
        starts = [text.find_position(row, start) for row, start, _ in self.found]
        if step > 0:
            index = next((i for i, start in enumerate(starts)
                          if start > here or start == here and not cursor.hasSelection()), 0)
        else:
            index = next((i for i in reversed(range(len(starts))) if starts[i] < here), len(starts) - 1)
        self.chosen.emit(*self.found[index])
        self.count.setText(f'{index + 1} of {len(self.found)}')

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.go(-1 if event.modifiers() & Qt.ShiftModifier else 1)
        elif event.key() == Qt.Key_Escape:
            self.close_bar()
        else:
            super().keyPressEvent(event)
