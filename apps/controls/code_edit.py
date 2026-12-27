"""Small Python text surface. Vim keys are opt-in and never own the system clipboard."""
from PySide6.QtCore import QSize, Signal, Qt
from PySide6.QtGui import QColor, QFontDatabase, QPainter, QTextCursor, QTextFormat
from PySide6.QtWidgets import QPlainTextEdit, QTextEdit, QWidget

from .theme import MINT


class Numbers(QWidget):
    def __init__(self, editor):
        super().__init__(editor)
        self.editor = editor
        self.setAttribute(Qt.WA_TransparentForMouseEvents)

    def sizeHint(self):
        digits = max(2, len(str(self.editor.blockCount())))
        return QSize(19 + digits * self.editor.fontMetrics().horizontalAdvance("9"), 0)

    def paintEvent(self, event):
        editor = self.editor
        rect = event.rect()
        block = editor.firstVisibleBlock()
        current = editor.textCursor().blockNumber()
        with QPainter(self) as painter:
            painter.setFont(editor.font())
            while block.isValid():
                y = round(editor.blockBoundingGeometry(block).translated(editor.contentOffset()).top())
                if y > rect.bottom():
                    break
                no = block.blockNumber()
                painter.setPen(QColor(MINT if no == current else "#8090a8"))
                painter.drawText(0, y, self.width()-12, editor.fontMetrics().height(),
                                 Qt.AlignRight | Qt.AlignVCenter, str(no+1))
                block = block.next()


def highlight_line(cursor):
    line = QTextEdit.ExtraSelection()
    line.format.setBackground(QColor("#202b39"))
    line.format.setProperty(QTextFormat.FullWidthSelection, True)
    line.cursor = cursor
    line.cursor.clearSelection()
    return line


class PythonText(QPlainTextEdit):
    mode_changed = Signal(str)
    complete = Signal()
    warning = Signal(str)

    def __init__(self):
        super().__init__()
        self.setAccessibleName("Python source")
        mono = QFontDatabase.systemFont(QFontDatabase.FixedFont)
        mono.setPixelSize(16)
        self.setFont(mono)
        self.setLineWrapMode(QPlainTextEdit.NoWrap)
        self.setTabStopDistance(4 * self.fontMetrics().horizontalAdvance(" "))
        self.setMinimumHeight(253)
        self.setStyleSheet("QPlainTextEdit { background:#121923; padding:9px 7px; }")
        self.gutter = Numbers(self)
        self.blockCountChanged.connect(self.margin)
        self.updateRequest.connect(self.gutter_update)
        self.cursorPositionChanged.connect(self.cursor_update)
        self.diagnostics = []
        self.register = None
        self.prefix = ""
        self.vim = self.normal = False
        self.margin()
        self.cursor_update()

    def margin(self):
        self.setViewportMargins(self.gutter.sizeHint().width(), 0, 0, 0)
        self.place_gutter()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.place_gutter()

    def place_gutter(self):
        view = self.viewport().geometry()
        w = self.gutter.sizeHint().width()
        self.gutter.setGeometry(view.left()-w, view.top(), w, view.height())

    def gutter_update(self, rect, delta):
        if delta:
            self.gutter.scroll(0, delta)
        else:
            self.gutter.update(0, rect.y(), self.gutter.width(), rect.height())

    def cursor_update(self):
        self.gutter.update()
        self.setExtraSelections([highlight_line(self.textCursor()), *self.diagnostics])

    def set_vim(self, enabled):
        self.vim = enabled
        self.set_normal(enabled)
        self.setFocus()

    def set_normal(self, normal):
        self.normal = normal
        self.prefix = ""
        self.setCursorWidth(self.fontMetrics().horizontalAdvance("m") if normal else 2)
        self.mode_changed.emit("NORMAL" if normal else "INSERT" if self.vim else "Edit")

    def insertFromMimeData(self, data):
        if "\u2028" in data.text() or "\u2029" in data.text():
            self.warning.emit("Paste cancelled. Escape literal Unicode line or paragraph separators in Python source.")
            return
        super().insertFromMimeData(data)

    def keyPressEvent(self, event):
        key, mods = event.key(), event.modifiers()
        if self.vim and key == Qt.Key_Escape:
            self.set_normal(True)
            return
        if key == Qt.Key_Space and mods == Qt.ControlModifier:
            self.complete.emit()
            return
        if self.isReadOnly():
            return super().keyPressEvent(event)
        if self.normal:
            if mods == Qt.ControlModifier and key == Qt.Key_R:
                self.redo()
            elif mods & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier):
                super().keyPressEvent(event)
            elif key in (Qt.Key_Tab, Qt.Key_Backtab):
                self.focusNextPrevChild(key == Qt.Key_Tab and not mods & Qt.ShiftModifier)
            elif key in (Qt.Key_Up, Qt.Key_Down, Qt.Key_Left, Qt.Key_Right, Qt.Key_PageDown,
                         Qt.Key_PageUp, Qt.Key_Home, Qt.Key_End):
                self.prefix = ""
                super().keyPressEvent(event)
            elif event.text():
                self.motion(event.text())
            return
        if key == Qt.Key_Tab and mods == Qt.NoModifier:
            self.insertPlainText(" " * (4 - self.textCursor().positionInBlock() % 4))
            return
        if key in (Qt.Key_Enter, Qt.Key_Return) and mods in (Qt.NoModifier, Qt.ShiftModifier):
            cursor = self.textCursor()
            cursor.beginEditBlock()
            cursor.removeSelectedText()
            cursor.movePosition(QTextCursor.StartOfBlock, QTextCursor.KeepAnchor)
            before = cursor.selectedText()
            cursor.setPosition(cursor.selectionEnd())
            indent = before[:len(before)-len(before.lstrip())]
            cursor.insertText("\n" + indent + ("    " if before.rstrip().endswith(":") else ""))
            cursor.endEditBlock()
            self.setTextCursor(cursor)
            return
        super().keyPressEvent(event)

    def motion(self, key):
        cursor = self.textCursor()
        cursor.clearSelection()
        move = cursor.movePosition
        directions = {"h": QTextCursor.Left, "j": QTextCursor.Down, "k": QTextCursor.Up,
                      "l": QTextCursor.Right, "w": QTextCursor.NextWord, "b": QTextCursor.PreviousWord,
                      "e": QTextCursor.EndOfWord, "0": QTextCursor.StartOfBlock, "$": QTextCursor.EndOfBlock,
                      "gg": QTextCursor.Start, "G": QTextCursor.End}
        key, self.prefix = self.prefix + key, ""
        if key in ("d", "y", "g"):
            self.prefix = key
            return
        if key in directions:
            move(directions[key])
        elif key == "u":
            self.undo()
            return
        elif key == "x":
            if not cursor.atBlockEnd():
                cursor.deleteChar()
        elif key in ("i", "a", "A", "I", "o", "O"):
            if key == "a" and not cursor.atBlockEnd():
                move(QTextCursor.Right)
            elif key == "A":
                move(QTextCursor.EndOfBlock)
            elif key in ("I", "o", "O"):
                text = cursor.block().text()
                indent = text[:len(text)-len(text.lstrip())]
                move(QTextCursor.StartOfBlock)
                if key == "o":
                    move(QTextCursor.EndOfBlock)
                    cursor.insertText("\n" + indent)
                else:
                    if key == "O":
                        cursor.insertText(indent + "\n")
                        move(QTextCursor.PreviousBlock)
                    cursor.setPosition(cursor.block().position() + len(indent))
            self.set_normal(False)
        elif key in ("dd", "yy"):
            self.register = cursor.block().text()
            if key == "dd":
                move(QTextCursor.StartOfBlock)
                if not move(QTextCursor.NextBlock, QTextCursor.KeepAnchor):
                    move(QTextCursor.EndOfBlock)
                    move(QTextCursor.StartOfBlock, QTextCursor.KeepAnchor)
                    move(QTextCursor.Left, QTextCursor.KeepAnchor)
                cursor.removeSelectedText()
        elif key in ("p", "P") and self.register is not None:
            if key == "p":
                move(QTextCursor.EndOfBlock)
                cursor.insertText("\n" + self.register)
            else:
                move(QTextCursor.StartOfBlock)
                cursor.insertText(self.register + "\n")
                move(QTextCursor.PreviousBlock)
            move(QTextCursor.StartOfBlock)
        self.setTextCursor(cursor)
