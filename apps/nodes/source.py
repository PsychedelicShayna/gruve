"""The code of what is selected, in its own file, and what can be done at the cursor."""
import ast
from dataclasses import replace
from pathlib import Path

from PySide6.QtCore import QEvent, Qt, QTimer, Signal
from PySide6.QtWidgets import QCheckBox, QHBoxLayout, QLabel, QPushButton, QVBoxLayout, QWidget

from ..editor import CodeEditor
from ..editor.languages import LANGUAGES
from ...shape.nodes.shelf import LIBRARY
from . import look
from .pieces import show_value

LANGUAGE = {'.py': 'python', '.md': 'markdown'}
# For reading. Problems in the library are not for whoever looks at it.
FINISHED = replace(LANGUAGES['python'], checked=False)


def find_calls(text):
    """Every Model(...) and Text(...) in a text, as (name, first place, last place, call). Places are (row, column)."""
    try:
        tree = ast.parse(text)
    except SyntaxError:
        return []
    return [
        (item.func.id, (item.lineno - 1, item.col_offset), (item.end_lineno - 1, item.end_col_offset), item)
        for item in ast.walk(tree)
        if isinstance(item, ast.Call) and getattr(item.func, 'id', '') in ('Model', 'Text')
    ]


def find_word(text, row, column):
    line = (text.split('\n') + [''])[min(row, text.count('\n'))]
    start = end = min(column, len(line))
    while start and (line[start - 1].isalnum() or line[start - 1] == '_'):
        start -= 1
    while end < len(line) and (line[end].isalnum() or line[end] == '_'):
        end += 1
    return line[start:end]


class Source(QWidget):
    save_wanted = Signal()
    row_changed = Signal(int)          # The line that the cursor is in, from 1, when a person moved it.
    model_wanted = Signal(str, object, object)  # The constructor, what to do with a new one, and where.
    definition_wanted = Signal(object)  # A Known.
    file_wanted = Signal(str)
    back_wanted = Signal()
    copy_wanted = Signal()             # To change what belongs to GRUVE.
    vim_wanted = Signal(bool)

    def __init__(self, services, parent=None):
        super().__init__(parent, objectName='side')
        self.document = None
        self.is_setting = False
        box = QVBoxLayout(self)
        box.setContentsMargins(0, 0, 0, 0)
        box.setSpacing(0)
        head = QHBoxLayout()
        head.setContentsMargins(14, 8, 10, 6)
        head.setSpacing(10)
        self.title = QLabel()
        self.title.setFont(look.sans(14, 600))
        self.note = QLabel()
        self.note.setStyleSheet(f'color: {look.FAINT}; font-size: 12px')
        self.mine = QPushButton('Copy to my folder', objectName='quiet')
        self.mine.clicked.connect(self.copy_wanted)
        self.back = QPushButton(objectName='quiet')
        self.back.clicked.connect(self.back_wanted)
        head.addWidget(self.title)
        head.addWidget(self.note, 1)
        head.addWidget(self.mine)
        head.addWidget(self.back)
        box.addLayout(head)
        self.editor = CodeEditor(services)
        self.editor.setMinimumWidth(200)
        self.editor.surface.set_font(look.mono(13))
        box.addWidget(self.editor, 1)
        strip = QHBoxLayout()
        strip.setContentsMargins(10, 4, 10, 6)
        self.chip = QPushButton(objectName='quiet')
        self.chip.clicked.connect(self.use_chip)
        self.chip.setFocusPolicy(Qt.NoFocus)
        strip.addWidget(self.chip)
        strip.addStretch(1)
        self.vim = QCheckBox('Vim keys')
        self.vim.setFocusPolicy(Qt.NoFocus)
        self.vim.setChecked(True)
        self.vim.toggled.connect(self.vim_wanted)
        strip.addWidget(self.vim)
        self.strip = QWidget()
        self.strip.setLayout(strip)
        self.strip.setFixedHeight(38)
        box.addWidget(self.strip)
        self.catching_up = 0  # Versions that the editor was given and may not show yet.
        self.name = ''  # The node whose code is shown, or '' for the whole file.
        self.cursor = 0, 0
        self.at = None  # What is at the cursor: ('Model', …), ('Text', …) or ('name', Known).
        self.typing = QTimer(self, singleShot=True, interval=120)
        self.typing.timeout.connect(self.take)
        self.editor.changed.connect(self._note_change)
        self.editor.cursor_moved.connect(self._follow)
        self.editor.save_requested.connect(self.save_wanted)
        self.editor.surface.viewport().installEventFilter(self)
        self.editor.surface.installEventFilter(self)
        self._set_chip(None)

    def show_document(self, document, name='', face=None, back=''):
        """Show a file, at one node of it if a face is given. `back` is what else was open, if anything was."""
        self.take()
        if self.document is not document:
            if self.document:
                self.document.reshaped.disconnect(self._reshape)
                self.document.saved.disconnect(self._note_saved)
            self.document, self.catching_up, self.cursor = document, 0, (0, 0)
            document.reshaped.connect(self._reshape)
            document.saved.connect(self._note_saved)
            self.is_setting = True
            is_finished = document.is_library and document.path.suffix == '.py'
            language = FINISHED if is_finished else LANGUAGE.get(document.path.suffix, 'text')
            self.editor.open(document.text, language, document.path.name, read_only=document.is_library)
            self.is_setting = False
            if not document.is_library:
                self.editor.mark_saved(document.saved_text)
        place = f'gruve/{document.path.relative_to(LIBRARY)}, read only' if document.is_library else document.key
        self.name = name
        self.title.setText(name or document.path.name)
        self.note.setText('' if place == self.title.text() else f'in {place}' if name else place)
        self.note.setToolTip(str(document.path))
        self.mine.setVisible(document.is_library and document.path.parent.name == 'examples')
        self.back.setText(f'Back to {back}')
        self.back.setVisible(bool(back))
        self._set_chip(None)
        if face:  # First to its end and then to its beginning, so that as much of it as possible can be seen.
            self.go_to(face.end_row - 1)
            self.go_to(max(0, face.row - 1))

    def _note_change(self):
        if not self.is_setting:
            self.typing.start()

    def take(self, text=None):
        """Give what was typed to the document now.

        Neovim does the editing, a moment later. So while the editor has yet to show a change that
        came from the canvas, the document is the newer of the two.
        """
        self.typing.stop()
        if self.document and not self.document.is_library and not self.catching_up:
            text = self.editor.text() if text is None else text
            if text != self.document.text:
                self.document.type(text)

    def settle(self, done):
        """Do something once every key that was pressed so far counts, such as saving."""
        def go(text):
            if text is not None:
                self.take(text)
            done()

        self.editor.read(go) if self.document else done()

    def _reshape(self):
        self.typing.stop()
        document = self.document
        self.catching_up += 1

        def follow(text):
            if self.document is document:
                self.catching_up -= 1
                if text is not None:
                    self.take(text)  # Someone may have typed in the meantime.
                    self._find_at_cursor()

        self.editor.replace_all(document.text)
        self.editor.read(follow)

    def _note_saved(self):
        self.editor.mark_saved(self.document.text)

    def go_to(self, row, column=0):
        self.is_setting = True
        self.editor.go_to(row, column)
        self.is_setting = False

    # At the cursor ------------------------------------------------------------------------------

    def _follow(self, row, column):
        if self.is_setting or not self.document:
            return
        self.cursor = row, column
        self._find_at_cursor()
        if self.editor.surface.hasFocus() or self.editor.hasFocus():
            self.row_changed.emit(row + 1)

    def _find_at_cursor(self):
        """Offer what can be done with what is at the cursor."""
        text, (row, column), found = self.editor.text(), self.cursor, None
        if self.document.path.suffix == '.py':
            for name, start, end, call in find_calls(text):
                if start <= (row, column) <= end:
                    found = name, start, end, call
        if not found and self.document.path.suffix == '.py':
            known = self.document.shelf.names(self.document.path).get(find_word(text, row, column))
            found = known and ('name', known)
        self._set_chip(found)

    def _set_chip(self, found):
        self.at = found
        self.chip.setVisible(bool(found))
        if not found:
            return
        if found[0] == 'Model':
            self.chip.setText(f'{show_value(ast.unparse(found[3]))}   Choose a model · F12')
        elif found[0] == 'Text':
            self.chip.setText(f'{show_value(ast.unparse(found[3]))}   Open · F12')
        else:
            known = found[1]
            where = 'GRUVE' if known.is_library else known.path.name
            self.chip.setText(f'{known.face.name}, from {where}   Open · F12')

    def use_chip(self):
        if not self.at:
            return
        kind, *rest = self.at
        if kind == 'name':
            self.definition_wanted.emit(rest[0])
        elif kind == 'Text':
            call = rest[2]
            if call.args and isinstance(call.args[0], ast.Constant):
                self.file_wanted.emit(str(call.args[0].value))
        elif not self.document.is_library:
            self._open_model(rest[0])

    def _open_model(self, start):
        place = self.chip.mapToGlobal(self.chip.rect().topLeft())

        def put(words):
            """Write a new constructor where the old one stands. It begins at the same place."""
            text = self.document.text
            for name, first, last, _ in find_calls(text):
                if name == 'Model' and first == start:
                    rows = text.split('\n')
                    # Python counts columns in bytes.
                    head = rows[first[0]].encode()[:first[1]].decode()
                    tail = rows[last[0]].encode()[last[1]:].decode()
                    rows[first[0]:last[0] + 1] = [f'{head}{words}{tail}']
                    self.document.replace('\n'.join(rows))
                    return

        self.take()
        call = next((item for name, first, _, item in find_calls(self.document.text) if first == start), None)
        if call:
            self.model_wanted.emit(ast.unparse(call), put, place)

    def eventFilter(self, watched, event):
        if event.type() == QEvent.KeyPress and event.key() == Qt.Key_F12:
            self.use_chip()
            return True
        if event.type() == QEvent.MouseButtonDblClick:
            QTimer.singleShot(60, lambda: self.at and self.at[0] == 'Model' and self.use_chip())
        return False

    @property
    def path(self) -> Path:
        return self.document and self.document.path
