"""The source of whatever is selected, always the whole real file, with the line that uses it above."""
from PySide6.QtCore import QEvent, QPoint, Qt, Signal
from PySide6.QtWidgets import QFrame, QLineEdit, QStackedWidget, QVBoxLayout, QWidget

from .look import FAINT, MUTED, box, make_button, make_label, mono, name, set_look


class SourcePane(QWidget):
    line_changed = Signal(str)       # Somebody rewrote the line that uses the selected node.
    line_left = Signal()             # Escape in that line.
    uses_wanted = Signal(QPoint)
    person_moved = Signal(int)       # The line, from 1, that somebody went to in the text.
    load_wanted = Signal()           # Take the text from the disk, after others changed it.
    keep_wanted = Signal()

    def __init__(self):
        super().__init__()
        self.buffer = None
        self.line, self.sent = "", None  # The line as it is in the text, and what somebody made of it last.
        self.title = make_label("", 14, weight=600, called="Source file")
        self.note = make_label("", 12, MUTED, called="Source note")
        self.uses = make_button("", lambda: self.uses_wanted.emit(self.uses.mapToGlobal(QPoint(0, self.uses.height()))),
                                "flat", called="Uses", tip="Show where this is used")
        self.uses.hide()
        head = box(gap=8, margin=(12, 8, 10, 0))
        head.addWidget(self.title, 1)
        head.addWidget(self.note)
        head.addWidget(self.uses)
        self.note.setSizePolicy(self.uses.sizePolicy())

        self.call = name(QLineEdit(), "Call line")
        self.call.setFont(mono(13))
        self.call.setProperty("look", "code")
        self.call.setToolTip("The line of the graph that uses the selected node. Change it and press Enter.")
        self.call.editingFinished.connect(self.apply_line)
        self.call.textEdited.connect(self._note_typing)
        self.call.installEventFilter(self)
        call_row = box(gap=0, margin=(12, 6, 12, 6))
        call_row.addWidget(self.call)

        self.banner = QFrame()
        self.banner.setProperty("look", "banner")
        self.warning = make_label("", 13, wraps=True, called="File warning")
        row = box(self.banner, gap=8, margin=(10, 6, 8, 6))
        row.addWidget(self.warning, 1)
        self.load_button = make_button("Load it", self.load_wanted.emit, called="Load from disk")
        row.addWidget(self.load_button)
        row.addWidget(make_button("Keep mine", self.keep_wanted.emit))
        self.banner.hide()
        banner_row = box(gap=0, margin=(12, 0, 12, 6))
        banner_row.addWidget(self.banner)

        self.stack = QStackedWidget()
        self.empty = make_label("Select a node to see its code.", 14, FAINT)
        self.empty.setAlignment(Qt.AlignCenter)
        self.stack.addWidget(self.empty)
        column = QVBoxLayout(self)
        column.setContentsMargins(0, 0, 0, 0)
        column.setSpacing(0)
        column.addLayout(head)
        column.addLayout(call_row)
        column.addLayout(banner_row)
        column.addWidget(self.stack, 1)
        self.show_line(None)

    @property
    def editor(self):
        return self.buffer.editor if self.buffer else None

    def show_buffer(self, buffer, title):
        """Show an open file. Its editor is put here for good."""
        self.title.setText(title)
        self.title.setToolTip(str(buffer.place))
        is_new = buffer is not self.buffer
        self.buffer = buffer
        self.show_note()
        if not is_new:
            return
        if self.stack.indexOf(buffer.editor) < 0:
            self.stack.addWidget(buffer.editor)
            buffer.editor.cursor_moved.connect(lambda row, _: self._follow(buffer, row))
        self.stack.setCurrentWidget(buffer.editor)

    def show_note(self):
        """What there is to know about the file, next to its name."""
        if self.buffer:
            is_changed = self.buffer.is_ours and self.buffer.is_changed
            self.note.setText("not saved" if is_changed else "" if self.buffer.is_ours else "only to read")

    def forget(self, path):
        """This file is being closed."""
        if self.buffer and self.buffer.path == path:
            self.show_nothing()

    def show_nothing(self):
        self.buffer = None
        self.title.setText("")
        self.note.setText("")
        self.show_uses(0)
        self.show_line(None)
        self.stack.setCurrentWidget(self.empty)

    def show_uses(self, count):
        self.uses.setVisible(count > 0)
        self.uses.setText(f"used in {count} place{'' if count == 1 else 's'}")

    def show_warning(self, text, can_load=True):
        self.banner.setVisible(bool(text))
        self.warning.setText(text)
        self.load_button.setVisible(can_load)

    # The line above --------------------------------------------------------------------------

    def show_line(self, line):
        """The line of the graph for the selected node, or None if there is none."""
        self.line, self.sent = line or "", None
        self.call.setEnabled(line is not None)
        self.call.setPlaceholderText("" if line is not None else "The line that uses the selected node")
        self.call.setText(self.line)
        self.call.setCursorPosition(0)
        set_look(self.call, "code")

    def _note_typing(self):
        self.sent = None
        set_look(self.call, "code")

    def apply_line(self):
        said = self.call.text()
        if self.call.isEnabled() and said not in (self.line, self.sent):
            self.sent = said
            self.line_changed.emit(said)

    def refuse_line(self):
        """What was typed cannot be drawn. It stays there to be put right, or Escape brings the old line back."""
        set_look(self.call, "bad")

    def eventFilter(self, watched, event):
        if event.type() == QEvent.KeyPress and event.key() == Qt.Key_Escape:
            self.show_line(self.line)
            self.line_left.emit()
            return True
        return False

    # The cursor ----------------------------------------------------------------------------

    def _follow(self, buffer, row):
        if buffer is self.buffer and not buffer.moves:
            self.person_moved.emit(row + 1)

    def go_to(self, line, last=None, column=0, *, focuses=False):
        """Go to a line, from 1, so that the lines until `last` are in view as well."""
        editor = self.buffer.editor

        def work():
            if last and last > line:
                editor.go_to(last - 1, 0)
            editor.go_to(line - 1, column)
        self.buffer.move(work)
        if focuses:
            editor.setFocus()
