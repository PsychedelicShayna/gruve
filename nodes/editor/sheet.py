"""A question in front of the window: a name for something, or whether to go on."""
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QColor, QPainter
from PySide6.QtWidgets import QApplication, QFrame, QLineEdit, QPushButton, QVBoxLayout, QWidget

from gruve.nodes.writer import CannotEdit

from .look import INK, MUTED, RED, box, fit_height, font, make_button, make_label, name

WIDTH, MARGIN = 440, 18


class Sheet(QWidget):
    """Covers the window until it is answered. What is below cannot be used meanwhile."""

    def __init__(self, host, title, text="", *, buttons, field=None, value="", check=None):
        """`buttons` are (title, what to do, look), and the first is what Enter means.

        With a `field`, that is its label, and what was typed goes to the first button's function. `check`
        may raise CannotEdit while somebody types.
        """
        super().__init__(host)
        self.host, self.check = host, check
        self.home = QApplication.focusWidget()
        self.covered = [child for child in host.children()
                        if isinstance(child, QWidget) and child is not self and child.isEnabled()
                        and not isinstance(child, Sheet)]
        self.panel = QFrame(self)
        self.panel.setProperty("look", "popup")
        self.panel.setFixedWidth(WIDTH)
        column = box(self.panel, vertical=True, gap=10, margin=MARGIN)
        for said, *look in ((title, 16, INK, 600, "Question"), (text, 13, MUTED, 400, "Details")):
            if said:
                size, color, weight, called = look
                label = make_label(said, size, color, weight, called=called, wraps=True)
                fit_height(label, WIDTH - 2 * MARGIN)
                column.addWidget(label)
        self.field = self.trouble = None
        if field:
            self.field = name(QLineEdit(value), field)
            self.field.setFont(font(14))
            self.field.textChanged.connect(self._check)
            self.trouble = make_label("", 12, RED, called="Problem with the name", wraps=True)
            column.addWidget(self.field)
            column.addWidget(self.trouble)
        row = box(gap=8)
        row.addStretch()
        made = []
        for number, (said, work, look) in enumerate(buttons):
            made.append(make_button(said, lambda work=work, number=number: self._answer(work, number), look))
        self.first = made[0]
        for button in reversed(made):  # What Enter means stands at the right.
            row.addWidget(button)
        column.addSpacing(4)
        column.addLayout(row)
        outer = QVBoxLayout(self)
        outer.setContentsMargins(0, 0, 0, 0)
        outer.addSpacing(110)
        outer.addWidget(self.panel, 0, Qt.AlignHCenter)
        outer.addStretch()
        for child in self.covered:
            child.setEnabled(False)
        host.installEventFilter(self)
        self.setGeometry(host.rect())
        self.show()
        self.raise_()
        if self.field:
            self.field.setFocus()
            self.field.setSelection(0, len(value.partition(".")[0]))  # Without the ending, which seldom changes.
            self._check(value)
        else:
            self.first.setFocus()

    def _check(self, typed):
        problem = ""
        if self.check:
            try:
                self.check(typed)
            except CannotEdit as refusal:
                problem = str(refusal)
        self.trouble.setText(problem if typed.strip() else "")
        fit_height(self.trouble, WIDTH - 2 * MARGIN)
        self.first.setEnabled(not problem and bool(typed.strip()))

    def _answer(self, work, number):
        typed = self.field.text().strip() if self.field and number == 0 else None
        self.end()
        if work:
            work(typed) if typed is not None else work()

    def end(self):
        self.host.removeEventFilter(self)
        for child in self.covered:
            child.setEnabled(True)
        self.hide()
        if self.home:
            self.home.setFocus()
        self.deleteLater()

    def eventFilter(self, watched, event):
        if event.type() == QEvent.Resize:
            self.setGeometry(self.host.rect())
        return False

    def keyPressEvent(self, event):
        """Keys that neither the field nor a button has a use for come here."""
        if event.key() == Qt.Key_Escape:
            self.end()
        elif event.key() in (Qt.Key_Return, Qt.Key_Enter):
            chosen = QApplication.focusWidget()
            button = chosen if isinstance(chosen, QPushButton) and self.isAncestorOf(chosen) else self.first
            if button.isEnabled():
                button.click()

    def mousePressEvent(self, event):
        event.accept()

    def paintEvent(self, event):
        QPainter(self).fillRect(self.rect(), QColor(10, 14, 20, 150))
