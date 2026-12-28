"""The text on screen: line numbers, caret, selection and marks.

Without Vim keys this is an ordinary Qt text field. With them it never changes its own text. Keys,
clicks, pasted text and input methods go to `hands` instead, and what comes back is drawn here.
"""
from PySide6.QtCore import QElapsedTimer, QEvent, QRect, QRectF, QSize, Qt, QTimer, Signal
from PySide6.QtGui import (
    QColor, QFontDatabase, QInputMethodEvent, QPainter, QPalette, QTextCharFormat, QTextCursor, QTextLayout, QTextLine,
    QTextOption,
)
from PySide6.QtWidgets import QApplication, QPlainTextEdit, QTextEdit, QWidget

from .colors import SyntaxColors, style_scrollbars
from .exact_text import clean
from .mirror import MirroredText
from .viewport import Viewport

PADDING = 4  # Pixels between the line numbers and the text.


class Gutter(QWidget):
    """Line numbers, and a dot where there is a problem."""

    def __init__(self, surface):
        super().__init__(surface)
        self.surface = surface
        self.numbered, self.relative = True, False
        self.problems = {}  # Line number to color.

    def set_option(self, name, value):
        """Take over Vim's 'number' or 'relativenumber'."""
        if name == 'number':
            self.numbered = value
        else:
            self.relative = value
        self.surface.fit_gutter()

    def set_problems(self, rows):
        if rows != self.problems:
            self.problems = rows
            self.update()

    def update_line(self, block):
        """The caret has come to this line, or left it."""
        if self.relative:
            self.update()  # All of the others have another number now.
        else:
            area = self.surface.find_line_area(block)
            self.update(0, area.top(), self.width(), area.height())

    def sizeHint(self):
        digits = max(2, len(str(self.surface.blockCount()))) if self.numbered or self.relative else 0
        advance = self.surface.fontMetrics().horizontalAdvance('9')
        return QSize(advance * digits + round(advance * 2.2) + PADDING, 0)

    def paintEvent(self, event):
        surface, palette = self.surface, self.surface.colors_of_editor
        block, current = surface.firstVisibleBlock(), surface.find_caret_block().blockNumber()
        advance, height = surface.fontMetrics().horizontalAdvance('9'), surface.fontMetrics().height()
        while surface.find_line_area(block).bottom() < event.rect().top() and block.next().isValid():
            block = block.next()
        with QPainter(self) as painter:
            caret = surface.find_caret_area()
            painter.fillRect(QRectF(self.width() - PADDING, caret.top(), PADDING, caret.height()),
                             QColor(palette.current_line))
            painter.setFont(surface.font())
            painter.setRenderHint(QPainter.Antialiasing)
            while block.isValid():
                number, y = block.blockNumber(), surface.find_line_area(block).top()
                if y > event.rect().bottom():
                    break
                painter.setPen(QColor(palette.accent if number == current else palette.number))
                shown = abs(number - current) if self.relative and number != current else number + 1
                if self.numbered or self.relative and number != current:
                    area = QRect(0, y, round(self.width() - PADDING - advance * 1.2), height)
                    painter.drawText(area, Qt.AlignRight | Qt.AlignVCenter, str(shown))
                if number in self.problems:
                    size = advance * .6
                    painter.setPen(Qt.NoPen)
                    painter.setBrush(QColor(self.problems[number]))
                    left = self.width() - PADDING - advance * .9
                    painter.drawEllipse(QRectF(left, y + (height - size) / 2, size, size))
                block = block.next()


def build_mark(cursor, start, end, style):
    """Something behind or under the text from one position to another."""
    mark = QTextEdit.ExtraSelection()
    mark.cursor = QTextCursor(cursor)
    mark.cursor.setPosition(start)
    mark.cursor.setPosition(end, QTextCursor.KeepAnchor)
    mark.format = style
    return mark


def build_style(background=None, text=None):
    style = QTextCharFormat()
    if background:
        style.setBackground(QColor(background))
    if text:
        style.setForeground(QColor(text))
    return style


class Surface(QPlainTextEdit):
    person_scrolled = Signal()
    view_changed = Signal()     # Other lines may be on screen now.
    pressed = Signal()          # A key or mouse button, before it does anything.
    zoomed = Signal(int)
    hovered = Signal(object, object)  # The place under the pointer, and where that is on the screen.
    menu_wanted = Signal(object)      # Where on the screen.
    caret_moved = Signal()

    def __init__(self, palette, parent=None):
        super().__init__(parent)
        self.colors_of_editor = palette
        self.hands = None         # Takes the input while Vim keys are on.
        self.takers = []          # Asked for each key before anyone else, such as the list of completions.
        self.caret = 0            # Its position, which with Vim keys can differ from the end of the selection.
        self.shape = 'bar'
        self.matches = {}         # Line number to the start and end of each place that a search matches.
        self.marks = {'found': [], 'block': [], 'problem': []}
        self.preedit_caret = 0
        self.command_caret = None  # While a command is typed elsewhere: gives the area of its caret.
        self.top = 0, 0  # The first line on screen, and which of its rows.
        self.clicks, self.last_click = 0, QElapsedTimer()
        self.pointed = None  # The place under the pointer while a button is held.

        self.text = MirroredText(self.document())
        self.syntax = SyntaxColors(self.text, palette)
        self.view = Viewport(self, self.text)
        self.gutter = Gutter(self)
        self.styles = {'found': build_style(palette.found, palette.on_found),
                       'block': build_style(palette.selection, palette.selected_text)}

        self.setFrameShape(QPlainTextEdit.NoFrame)
        self.document().setDocumentMargin(0)  # Or fewer rows would fit at the start of the text than further on.
        self.setWordWrapMode(QTextOption.WrapAtWordBoundaryOrAnywhere)
        self.setStyleSheet(f'QPlainTextEdit {{ background: {palette.background}; border: 0; padding: 0; }}'
                           + style_scrollbars(palette))
        colors = self.palette()
        for role, color in (
            (QPalette.Text, palette.text), (QPalette.Base, palette.background),
            (QPalette.Highlight, palette.selection), (QPalette.HighlightedText, palette.selected_text),
        ):
            for group in (QPalette.Active, QPalette.Inactive):
                colors.setColor(group, role, QColor(color))
        self.setPalette(colors)
        mono = QFontDatabase.systemFont(QFontDatabase.FixedFont)
        mono.setPixelSize(16)
        self.set_font(mono)

        # A bar that comes and goes would change the room for the text, so that all of it is laid out again.
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOn)
        for bar in (self.verticalScrollBar(), self.horizontalScrollBar()):
            bar.rangeChanged.connect(lambda first, last, bar=bar: bar.setEnabled(last > first))
        self.adjusting = QTimer(self, singleShot=True, interval=0)
        self.adjusting.timeout.connect(self.view.fit_range)
        self.verticalScrollBar().rangeChanged.connect(lambda *_: self.adjusting.start())
        self.text.changed.connect(lambda *_: self.adjusting.start())
        self.set_wrap(False)

        self.verticalScrollBar().valueChanged.connect(self._notice_scroll)
        self.blockCountChanged.connect(self.fit_gutter)
        self.updateRequest.connect(self._update_gutter)
        self.cursorPositionChanged.connect(self._follow_cursor)

    def load(self, text):
        """Show another text from its start. ValueError, and no change, if it cannot be kept exactly."""
        self.text.load(text)
        self.set_matches([])
        for kind in self.marks:
            self.set_marks(kind, [])
        self.put_caret(0)
        self.view.put_on_top(self.view.find_row(0))
        self.horizontalScrollBar().setValue(0)

    # Layout ------------------------------------------------------------------------------

    def set_font(self, font):
        with self.view.laid_out_again(self.viewport().height()):
            self.setFont(font)
            self.setTabStopDistance(4 * self.fontMetrics().horizontalAdvance(' '))
            self.fit_gutter()

    def set_wrap(self, wrap):
        with self.view.laid_out_again(self.viewport().height()):
            self.setLineWrapMode(QPlainTextEdit.WidgetWidth if wrap else QPlainTextEdit.NoWrap)
            self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff if wrap else Qt.ScrollBarAlwaysOn)
        self.view_changed.emit()

    def fit_gutter(self, *_):
        width = self.gutter.sizeHint().width()
        self.setViewportMargins(width, 0, 0, 0)
        area = self.contentsRect()
        self.gutter.setGeometry(area.left(), area.top(), width, self.viewport().height())
        self.gutter.update()

    def resizeEvent(self, event):
        with self.view.laid_out_again(event.oldSize().height()):
            super().resizeEvent(event)
            self.fit_gutter()
        self.view_changed.emit()

    def _update_gutter(self, area, moved):
        if moved:
            self.gutter.update()
        else:
            self.gutter.update(0, area.y(), self.gutter.width(), area.height())

    def _notice_scroll(self, value):
        self.view_changed.emit()
        # The value also changes when lines further up turn out to be wrapped, and then nothing has moved.
        block = self.firstVisibleBlock()
        top = block.blockNumber(), value - block.firstLineNumber()
        if top != self.top:
            self.top = top
            if not self.view.moving:
                self.person_scrolled.emit()

    # Caret and marks ---------------------------------------------------------------------

    def find_caret_block(self):
        # Between a change of the text and the caret that comes with it, this can be past the end.
        return self.document().findBlock(min(self.caret, self.document().characterCount() - 1))

    def find_caret_place(self):
        block = self.find_caret_block()
        return block.blockNumber(), self.caret - block.position()

    def find_line_area(self, block):
        """Where a line is on screen, with all of its rows."""
        return self.blockBoundingGeometry(block).translated(self.contentOffset()).toAlignedRect()

    def _update_caret_row(self):
        area = self.find_caret_area().toAlignedRect()
        self.viewport().update(0, area.top() - 1, self.viewport().width(), area.height() + 2)
        self.gutter.update_line(self.find_caret_block())

    def _move_caret(self, position):
        self._update_caret_row()
        self.caret = position
        self._update_caret_row()
        self.caret_moved.emit()

    def _follow_cursor(self):
        if not self.hands:
            self._move_caret(self.textCursor().position())

    def put_caret(self, position, selection=None):
        """Draw the caret somewhere and select a range, as its two ends, without scrolling."""
        anchor, end = selection or (position, position)
        cursor = self.textCursor()
        if (cursor.anchor(), cursor.position()) != (anchor, end):
            cursor.setPosition(anchor)
            cursor.setPosition(end, QTextCursor.KeepAnchor)
            with self.view.held():
                self.setTextCursor(cursor)
        self._move_caret(position)

    def set_shape(self, shape):
        """How the caret looks: bar, block, underline, or none while a command is typed."""
        if shape != self.shape:
            self.shape = shape
            self._update_caret_row()

    def set_matches(self, places):
        """Show where a search matches, as the line and the columns between which each one is."""
        matches = {}
        for row, start, end in places:
            matches.setdefault(row, []).append((start, end))
        if matches != self.matches:
            self.matches = matches
            self.viewport().update()

    def set_marks(self, kind, places):
        """Mark ranges: 'found', 'block' or 'problem'. Each is (start, end) or (start, end, style)."""
        if places or self.marks[kind]:
            cursor = QTextCursor(self.document())
            self.marks[kind] = [build_mark(cursor, start, end, style[0] if style else self.styles[kind])
                                for start, end, *style in places]
            self.setExtraSelections([*self.marks['problem'], *self.marks['found'], *self.marks['block']])

    def find_caret_area(self):
        """Where the caret is drawn, as wide as the character under it."""
        block = self.find_caret_block()
        layout, column = block.layout(), self.caret - block.position()
        if layout.preeditAreaText():
            column = layout.preeditAreaPosition() + self.preedit_caret
        shift = self.blockBoundingGeometry(block).translated(self.contentOffset()).topLeft()
        line = layout.lineForTextPosition(column)
        if not line.isValid():
            return QRectF(shift.x(), shift.y(), self.fontMetrics().horizontalAdvance(' '), self.fontMetrics().height())
        left, following = line.cursorToX(column)[0], layout.nextCursorPosition(column)
        width = self.fontMetrics().horizontalAdvance(' ')
        shown = block.text()[column:column + 1]
        if shown and shown != '\t' and following <= line.textStart() + line.textLength():
            width = line.cursorToX(following)[0] - left or width
        return QRectF(shift.x() + left, shift.y() + line.y(), width, line.height())

    def _paint_matches(self, painter, block, top):
        for start, end in self.matches.get(block.blockNumber(), ()):
            layout = block.layout()
            for index in range(layout.lineForTextPosition(start).lineNumber(), layout.lineCount()):
                line = layout.lineAt(index)
                first, last = line.textStart(), line.textStart() + line.textLength()
                if first >= end:
                    break
                left, right = (line.cursorToX(min(max(column, first), last))[0] for column in (start, end))
                painter.fillRect(QRectF(self.contentOffset().x() + left, top + line.y(), right - left, line.height()),
                                 QColor(self.colors_of_editor.match))

    def _paint_backgrounds(self, painter, area):
        """The line of the caret and the matches of a search. Qt draws the text and the selection over them."""
        caret = self.find_caret_area()
        painter.fillRect(QRectF(0, caret.top(), self.viewport().width(), caret.height()),
                         QColor(self.colors_of_editor.current_line))
        block = self.firstVisibleBlock()
        top = self.blockBoundingGeometry(block).translated(self.contentOffset()).top()
        while self.matches and block.isValid() and top <= area.bottom():
            height = self.blockBoundingRect(block).height()
            if top + height >= area.top():
                self._paint_matches(painter, block, top)
            block, top = block.next(), top + height

    def _paint_caret(self, painter):
        area, color = self.find_caret_area(), QColor(self.colors_of_editor.accent)
        if not self.hasFocus():
            painter.setPen(color)
            painter.drawRect(area.adjusted(.5, .5, -.5, -.5))
        elif self.shape == 'bar':
            painter.fillRect(QRectF(area.left(), area.top(), 2, area.height()), color)
        elif self.shape == 'underline':
            painter.fillRect(QRectF(area.left(), area.bottom() - 3, area.width(), 3), color)
        else:
            block = self.find_caret_block()
            column = self.caret - block.position()
            letter = QTextLayout.FormatRange()
            letter.start, letter.length = column, block.layout().nextCursorPosition(column) - column
            letter.format = build_style(text=self.colors_of_editor.on_accent)
            shift = self.blockBoundingGeometry(block).translated(self.contentOffset()).topLeft()
            painter.setClipRect(area)
            painter.fillRect(area, color)
            block.layout().draw(painter, shift, [letter], area)

    def paintEvent(self, event):
        with QPainter(self.viewport()) as painter:
            self._paint_backgrounds(painter, event.rect())
        super().paintEvent(event)
        if self.hands and self.shape != 'none':
            with QPainter(self.viewport()) as painter:
                self._paint_caret(painter)

    def focusInEvent(self, event):
        super().focusInEvent(event)
        self.viewport().update()

    def focusOutEvent(self, event):
        super().focusOutEvent(event)
        self.viewport().update()

    # Input -------------------------------------------------------------------------------

    def set_read_only(self, read_only):
        composes = self.testAttribute(Qt.WA_InputMethodEnabled)
        self.setReadOnly(read_only)
        if self.hands:  # Whether an input method works depends on the Vim mode, not on this.
            self.setAttribute(Qt.WA_InputMethodEnabled, composes)

    def set_hands(self, hands):
        """Hand the input over to Vim keys, or back to Qt with None."""
        self.hands = hands
        self.setCursorWidth(0 if hands else 2)
        self.setCenterOnScroll(bool(hands))  # As in Vim, the last line can go up to the top.
        self.setUndoRedoEnabled(not hands)
        self.setAcceptDrops(not hands)
        if not hands:
            self.setAttribute(Qt.WA_InputMethodEnabled, not self.isReadOnly())
        self._follow_cursor()
        self.viewport().update()

    def _find_taker(self, event):
        return next((taker for taker in (*self.takers, self.hands) if taker and taker.wants(event)), None)

    def event(self, event):
        # Otherwise a shortcut of the window, such as Ctrl+W, would win over the same key in here.
        if event.type() == QEvent.ShortcutOverride and (self.hands or self._find_taker(event)):
            event.setAccepted(bool(self._find_taker(event)))
            return True
        return super().event(event)

    def keyPressEvent(self, event):
        self.pressed.emit()
        if taker := self._find_taker(event):
            taker.press(event)
        elif self.hands:
            event.ignore()
        else:
            super().keyPressEvent(event)

    def inputMethodEvent(self, event):
        if not self.hands:
            super().inputMethodEvent(event)
            return
        if event.commitString() or event.replacementLength():
            self.hands.compose(event.commitString(), event.replacementStart(), event.replacementLength())
        if self.hands.show_preedit(event.preeditString()):
            return
        # Qt draws an unfinished word itself. It must not get to see the finished one, which it would insert.
        looks = [part for part in event.attributes()
                 if part.type in (QInputMethodEvent.TextFormat, QInputMethodEvent.Cursor)]
        carets = [part.start for part in looks if part.type == QInputMethodEvent.Cursor]
        self.preedit_caret = carets[0] if carets else len(event.preeditString())
        had_preedit = bool(self.textCursor().block().layout().preeditAreaText())
        if event.preeditString() or had_preedit:
            with self.view.held():
                super().inputMethodEvent(QInputMethodEvent(event.preeditString(), looks))
            if not event.preeditString():
                self.syntax.restore(self.textCursor().blockNumber())
        event.accept()

    def inputMethodQuery(self, query):
        """Where the window of an input method goes: to the command line while one is typed."""
        if query == Qt.ImCursorRectangle and self.command_caret:
            return self.command_caret()
        return super().inputMethodQuery(query)

    def insertFromMimeData(self, data):
        if self.hands:
            self.hands.paste(data.text())
        else:
            self.insert_text(data.text())

    def insert_text(self, text):
        """Put text in place of the selection, as one step to undo. This is for when there are no Vim keys."""
        lines, cursor = clean(text).replace('\r\n', '\n'), self.textCursor()
        cursor.beginEditBlock()  # Or it would be undone together with what was typed just before it.
        cursor.insertText(self.text.exact.show(lines))
        cursor.endEditBlock()
        self.ensureCursorVisible()

    def find_selected_text(self):
        parts = [mark.cursor for mark in self.marks['block']] or [self.textCursor()]
        return self.text.exact.restore('\n'.join(part.selectedText() for part in parts).replace('\u2029', '\n'))

    def createMimeDataFromSelection(self):
        # The clipboard outlives Python when the program quits, and would crash on an object made in Python.
        data = super().createMimeDataFromSelection()
        data.text()  # Qt fills it in when someone first asks, which would undo the following.
        for name in data.formats():
            data.removeFormat(name)
        data.setText(self.find_selected_text())  # In Qt's own, some characters are turned into others.
        return data

    def contextMenuEvent(self, event):
        self.menu_wanted.emit(event.globalPos())

    def find_place(self, point, between=False):
        """The line and column at a point: that of the character there, or of the nearest gap between two."""
        cursor = self.cursorForPosition(point)
        block, column = cursor.block(), cursor.positionInBlock()
        line = block.layout().lineForTextPosition(column)
        if not between and line.isValid():
            x = point.x() - self.blockBoundingGeometry(block).translated(self.contentOffset()).left()
            on = line.xToCursor(x, QTextLine.CursorOnCharacter)
            column = min(on, line.textStart() + line.textLength())
        return block.blockNumber(), column

    def mousePressEvent(self, event):
        self.pressed.emit()
        point = event.position().toPoint()
        if not self.hands or event.button() == Qt.RightButton:
            super().mousePressEvent(event)
        elif event.button() == Qt.MiddleButton:
            self.hands.click(*self.find_place(point, between=True))
            self.hands.paste(QApplication.clipboard().text(QApplication.clipboard().Mode.Selection))
        elif event.button() == Qt.LeftButton:
            quick = self.last_click.isValid() and self.last_click.elapsed() < QApplication.doubleClickInterval()
            self.clicks = self.clicks % 3 + 1 if quick else 1
            self.last_click.restart()
            self.pointed = place = self.find_place(point, between=self.shape == 'bar')
            if self.clicks > 1:
                self.hands.select(*place, 'viw' if self.clicks == 2 else 'V')
            elif event.modifiers() & Qt.ShiftModifier:
                self.hands.drag(*place)
            else:
                self.hands.click(*place)

    def mouseDoubleClickEvent(self, event):
        if self.hands:
            self.mousePressEvent(event)
        else:
            super().mouseDoubleClickEvent(event)

    def mouseMoveEvent(self, event):
        if not self.hands:
            super().mouseMoveEvent(event)
        elif event.buttons() & Qt.LeftButton and self.clicks == 1:
            point = event.position().toPoint()
            row, column = self.find_place(point)
            beyond = (point.y() > self.viewport().height()) - (point.y() < 0)
            place = min(max(row + beyond, 0), self.blockCount() - 1), column
            if place != self.pointed:
                self.pointed = place
                self.hands.drag(*place)

    def mouseReleaseEvent(self, event):
        if not self.hands:
            super().mouseReleaseEvent(event)

    def wheelEvent(self, event):
        if event.modifiers() & Qt.ControlModifier:
            self.zoomed.emit(1 if event.angleDelta().y() > 0 else -1)
            event.accept()
        else:
            super().wheelEvent(event)

    def viewportEvent(self, event):
        if event.type() == QEvent.ToolTip:
            self.hovered.emit(self.find_place(event.pos()), event.globalPos())
            return True
        return super().viewportEvent(event)
