"""The line under the text: mode, command line, messages, problems and position."""
from PySide6.QtCore import QElapsedTimer, QPoint, QRect, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QAccessible, QAccessibleAnnouncementEvent, QColor, QFont, QFontDatabase, QPainter
from PySide6.QtWidgets import QHBoxLayout, QLabel, QPlainTextEdit, QPushButton, QSizePolicy, QWidget

from .colors import style_scrollbars

LASTS = 1200  # Milliseconds for which a message stays, even if someone keeps typing.
MOST_LINES = 12


def announce(widget, text):
    """Have a screen reader say what is only seen, without moving the focus."""
    if QAccessible.isActive():
        QAccessible.updateAccessibility(QAccessibleAnnouncementEvent(widget, text))


def shorten(text):
    """One line of a message."""
    return ' '.join(text.split('\n')[0].split())


class Line(QWidget):
    """A command being typed, with its caret, or a message."""

    def __init__(self, palette):
        super().__init__()
        self.palette_of_editor = palette
        self.before = self.after = self.preedit = self.message = ''
        self.typing = False
        self.color = palette.text
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)

    def sizeHint(self):
        return QSize(100, self.fontMetrics().height() + 4)

    def show_command(self, before, after):
        self.typing, self.before, self.after, self.preedit = True, before, after, ''
        self.setAccessibleName(f'Command line {before}{after}')
        self.update()

    def show_message(self, text, color):
        self.typing, self.message, self.color = False, text, color
        self.setAccessibleName(text)
        self.setToolTip(text)
        self.update()

    def find_caret(self):
        """Where the caret of the command line is, for an input method's window."""
        x = self.fontMetrics().horizontalAdvance(self.before + self.preedit)
        shift = max(x + 12 - self.width(), 0)  # A long command moves to the left, so its end stays in sight.
        return QRect(x - shift, (self.height() - self.fontMetrics().height()) // 2, 2, self.fontMetrics().height())

    def paintEvent(self, event):
        metrics = self.fontMetrics()
        base = (self.height() + metrics.ascent() - metrics.descent()) // 2
        with QPainter(self) as painter:
            painter.setPen(QColor(self.palette_of_editor.text if self.typing else self.color))
            if not self.typing:
                painter.drawText(QPoint(0, base), metrics.elidedText(self.message, Qt.ElideRight, self.width()))
                return
            caret = self.find_caret()
            typed = metrics.horizontalAdvance(self.before + self.preedit)
            painter.drawText(QPoint(caret.left() - typed, base), self.before + self.preedit + self.after)
            if self.preedit:
                left = caret.left() - metrics.horizontalAdvance(self.preedit)
                painter.drawLine(left, base + 2, caret.left(), base + 2)
            painter.fillRect(caret, QColor(self.palette_of_editor.accent))


class Output(QPlainTextEdit):
    """A message of several lines, over the end of the text until the next key."""

    def __init__(self, palette, parent):
        super().__init__(parent)
        self.setReadOnly(True)
        self.setFocusPolicy(Qt.NoFocus)
        self.setFrameShape(QPlainTextEdit.NoFrame)
        self.setFont(QFontDatabase.systemFont(QFontDatabase.FixedFont))
        self.setAccessibleName('Output')
        self.setStyleSheet(f'QPlainTextEdit {{ background: {palette.panel}; color: {palette.text}; border: 0;'
                           f' border-top: 1px solid {palette.border}; padding: 4px 8px; }}' + style_scrollbars(palette))
        self.hide()

    def show_text(self, text, bottom):
        self.setPlainText(text)
        rows = min(text.count('\n') + 1, MOST_LINES)
        height = min(rows * self.fontMetrics().lineSpacing() + 20, bottom)
        self.setGeometry(0, bottom - height, self.parentWidget().width(), height)
        self.show()
        self.raise_()


class Strip(QWidget):
    problems_clicked = Signal()

    def __init__(self, palette, output):
        super().__init__()
        self.colors, self.output = palette, output
        self.setObjectName('strip')
        self.setAttribute(Qt.WA_StyledBackground)
        self.mode, self.pending, self.place = QLabel(), QLabel(), QLabel()
        self.line = Line(palette)
        self.problems = QPushButton()
        self.problems.setFlat(True)
        self.problems.setFocusPolicy(Qt.NoFocus)
        self.problems.setCursor(Qt.PointingHandCursor)
        self.problems.clicked.connect(self.problems_clicked)
        self.said = QElapsedTimer()
        self.hint = '', palette.muted  # Shown when there is nothing else to say.
        self.held = None               # A message, until something is typed.
        self.command = None
        self.waiting = ''
        self.timer = QTimer(self, singleShot=True, interval=40)
        self.timer.timeout.connect(lambda: self.pending.setText(self.waiting))

        row = QHBoxLayout(self)
        row.setContentsMargins(10, 3, 10, 3)
        row.setSpacing(12)
        row.addWidget(self.mode)
        row.addWidget(self.line, 1)
        for widget in (self.pending, self.problems, self.place):
            row.addWidget(widget)
        self.problems.hide()
        self.setStyleSheet(
            f'#strip {{ background: {palette.panel}; border-top: 1px solid {palette.border}; }}'
            f'#strip QLabel {{ background: transparent; color: {palette.muted}; }}'
            f'#strip QPushButton {{ background: transparent; border: 0; padding: 0 2px; color: {palette.error}; }}')

    def set_font_size(self, pixels):
        font, mono = QFont(self.font()), QFontDatabase.systemFont(QFontDatabase.FixedFont)
        font.setPixelSize(pixels)
        mono.setPixelSize(pixels)
        for widget in (self.mode, self.pending, self.place, self.problems):
            widget.setFont(font)
        self.line.setFont(mono)
        self.output.setFont(mono)

    def set_mode(self, name):
        self.mode.setText(name.capitalize() if name else '')
        self.mode.setVisible(bool(name))
        strong = name not in ('', 'NORMAL')
        self.mode.setStyleSheet(f'color: {self.colors.accent if strong else self.colors.muted}; font-weight: 600;')

    def set_place(self, row, column):
        self.place.setText(f'{row + 1}:{column + 1}')
        self.place.setAccessibleName(f'Line {row + 1}, column {column + 1}')

    def set_pending(self, text):
        """Keys that wait for more. A complete command would only flicker."""
        self.waiting = text
        if text:
            self.timer.start()
        else:
            self.timer.stop()
            self.pending.setText('')

    def set_problems(self, count, errors):
        self.problems.setVisible(bool(count))
        self.problems.setText(f'{count} problem' + 's' * (count != 1))
        color = self.colors.error if errors else self.colors.warning
        self.problems.setStyleSheet(f'color: {color};')
        self.problems.setAccessibleName(f'{count} problems. Go to the next one')

    def _refresh(self):
        if self.command:
            self.line.show_command(*self.command)
        elif self.held:
            self.line.show_message(*self.held)
        else:
            self.line.show_message(*self.hint)

    def set_command(self, command):
        """The command line as the text before and after its caret, or None when there is none."""
        self.command = command
        self._refresh()

    def set_preedit(self, text):
        self.line.preedit = text
        self.line.update()

    def set_hint(self, text, color):
        if (text, color) != self.hint:
            self.hint = text, color
            self._refresh()

    def say(self, text, kind=''):
        """Show a message until something is typed. `kind` is that of Neovim's msg_show event."""
        bad = 'err' in kind or kind == 'emsg'
        color = self.colors.error if bad else self.colors.warning if kind == 'wmsg' else self.colors.text
        self.said.start()
        if '\n' in text:
            self.output.show_text(text, self.y())
        else:
            self.held = shorten(text), color
            self._refresh()
        announce(self, text)

    def note_key(self):
        """Someone types on, so they have seen what was said."""
        self.output.hide()
        if self.held and self.said.elapsed() > LASTS:
            self.held = None
            self._refresh()
