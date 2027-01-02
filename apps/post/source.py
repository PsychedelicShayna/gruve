"""The source editor: Python with colors, names offered while typing, and a form for Model(…).

The form is not a panel that comes and goes with what a file contains. It opens where a Model is
written, on a double-click, and its fields are the parts the library's Model class has. Choosing in
it writes the constructor again, so the text stays the only place the choice is kept.
"""
import ast
from dataclasses import fields
import json
import keyword
import re

from PySide6.QtCore import QRect, QSignalBlocker, QSize, QStringListModel, Qt, Signal
from PySide6.QtGui import (QColor, QFont, QKeySequence, QPainter, QSyntaxHighlighter, QTextCharFormat, QTextCursor,
                           QTextFormat)
from PySide6.QtWidgets import (QCheckBox, QComboBox, QCompleter, QFormLayout, QFrame, QLabel, QPlainTextEdit,
                               QTextEdit, QWidget)

from ...shape.post import prelude
from ...shape.post.envelope import Envelope
from ...shape.post.world import MODELS
from . import theme

FORMS = {name: value for name, value in vars(prelude).items()
         if isinstance(value, type) and hasattr(value, 'CHOICES')}   # Library classes that get a form.
ENVELOPE_PARTS = sorted(name for name in dir(Envelope) if not name.startswith('_'))
_BOUND = re.compile(r'\b([A-Za-z_]\w*)\s*:=')


def find_call(text, position):
    """The Model(…) the position is in or on: (start, end, class, values), or None.

    It is found by its brackets, so it works in text that is half typed and does not parse.
    """
    for found in re.finditer(r'\b(' + '|'.join(FORMS) + r')\(', text):
        depth, quote, index = 0, None, found.end() - 1
        while index < len(text):
            char = text[index]
            if quote:
                if char == '\\':
                    index += 1
                elif char == quote:
                    quote = None
            elif char in '"\'':
                quote = char
            elif char in '([{':
                depth += 1
            elif char in ')]}':
                depth -= 1
                if depth == 0:
                    break
            index += 1
        else:
            continue
        if found.start() <= position <= index + 1:
            made = FORMS[found.group(1)]
            try:
                call = ast.parse(text[found.start():index + 1], mode='eval').body
                names = [field.name for field in fields(made)]
                values = {name: ast.literal_eval(arg) for name, arg in zip(names, call.args)}
                values.update({key.arg: ast.literal_eval(key.value) for key in call.keywords})
                return found.start(), index + 1, made, values
            except (SyntaxError, ValueError, TypeError):
                return None
    return None


def write_call(made, values):
    """The constructor as source, with only the parts that differ from the usual ones."""
    first, *rest = fields(made)
    said = [json.dumps(values.get(first.name, first.default), ensure_ascii=False)]
    for part in rest:
        value = values.get(part.name, part.default)
        if value != part.default:
            written = json.dumps(value, ensure_ascii=False) if isinstance(value, str) else repr(value)
            said.append(f'{part.name}={written}')
    return f'{made.__name__}({", ".join(said)})'


class ModelForm(QFrame):
    """The parts of one library class, each with what can be chosen for it."""
    chosen = Signal(str)   # The constructor as source text.

    def __init__(self, made, values, parent=None):
        super().__init__(parent, Qt.Popup)
        self.made, self.inputs = made, {}
        self.setObjectName('form')
        self.setStyleSheet(f'QFrame#form {{ background:{theme.RAISED}; border:1px solid #4b5b70; border-radius:10px; }}')
        layout = QFormLayout(self)
        layout.setContentsMargins(14, 12, 14, 12)
        layout.setSpacing(8)
        title = QLabel(f'{made.__name__}  ·  from the library')
        title.setFont(theme.font(13, 600))
        layout.addRow(title)
        for part in fields(made):
            value = values.get(part.name, part.default)
            if isinstance(part.default, bool):
                box = QCheckBox()
                box.setChecked(bool(value))
                box.toggled.connect(self._changed)
            else:
                box = QComboBox()
                choices = list(made.CHOICES.get(part.name, ()))
                box.setEditable(part.name not in made.CHOICES or part.name == 'name')
                box.addItems(choices if value in choices else [str(value), *choices])
                box.setCurrentText(str(value))
                box.setMinimumWidth(280)
                box.currentTextChanged.connect(self._changed)
            self.inputs[part.name] = box
            label = QLabel(part.name)
            label.setObjectName('muted')
            label.setFont(theme.mono(12))
            layout.addRow(label, box)
        self.about = QLabel()
        self.about.setObjectName('muted')
        self.about.setFont(theme.font(12))
        self.about.setWordWrap(True)
        layout.addRow(self.about)
        self._describe()

    def values(self):
        return {name: box.isChecked() if isinstance(box, QCheckBox) else box.currentText()
                for name, box in self.inputs.items()}

    def _describe(self):
        name = self.values().get('name', '')
        if 'tier' in self.inputs:
            # Dictation forces the default Anthropic tier. Remember the choice for other providers.
            tier = self.inputs['tier']
            editable = not name.startswith('anthropic/')
            if tier.isEnabled() != editable:
                with QSignalBlocker(tier):
                    if not editable:
                        self.other_tier = tier.currentText()
                    tier.setCurrentText(self.other_tier if editable else 'default')
                    tier.setEnabled(editable)
        known = MODELS.get(name)
        self.about.setText(known[0] if known else 'Not in the list of this build. It is written as you typed it.')

    def _changed(self, *_):
        self._describe()
        self.chosen.emit(write_call(self.made, self.values()))


class _Colors(QSyntaxHighlighter):
    def __init__(self, document, known, bound):
        super().__init__(document)
        self.known, self.bound_names = known, bound

        def look(shade, bold=False, italic=False):
            made = QTextCharFormat()
            made.setForeground(QColor(shade))
            if bold:
                made.setFontWeight(QFont.Weight.DemiBold)
            made.setFontItalic(italic)
            return made
        self.word = look(theme.VIOLET)
        self.text = look('#c5e8a8')
        self.note = look(theme.FAINT, italic=True)
        self.number = look(theme.GOLD)
        self.bound = look(theme.MINT, bold=True)
        self.edge = look(theme.MINT)
        self.library = look(theme.SKY)
        self.made = look('#f0c9ff')
        self.tokens = re.compile(
            r'(?P<note>#.*$)|(?P<text>[rbfRBF]{0,2}(?:"""|\'\'\'|"(?:\\.|[^"\\\n])*"?|\'(?:\\.|[^\'\\\n])*\'?))'
            r'|(?P<bound>\b[A-Za-z_]\w*(?=\s*:=))|(?P<def>(?<=\bdef )\w+)|(?P<number>\b\d+(?:\.\d+)?\b)'
            r'|(?P<name>\b[A-Za-z_]\w*\b)')

    def highlightBlock(self, line):
        triple = self.previousBlockState()   # 1 or 2: inside a text over several lines.
        start = 0
        if triple in (1, 2):
            close = line.find('"""' if triple == 1 else "'''")
            end = len(line) if close < 0 else close + 3
            self.setFormat(0, end, self.text)
            if close < 0:
                self.setCurrentBlockState(triple)
                return
            start = end
        self.setCurrentBlockState(0)
        for found in self.tokens.finditer(line, start):
            kind, span = found.lastgroup, found.span()
            if span[0] < start:   # Still inside a text in three quotes that ends on this line.
                continue
            if kind == 'text' and found.group().lstrip('rbfRBF')[:3] in ('"""', "'''"):
                mark = found.group().lstrip('rbfRBF')[:3]
                close = line.find(mark, found.start() + len(found.group()))
                self.setFormat(span[0], len(line) - span[0] if close < 0 else close + 3 - span[0], self.text)
                if close < 0:
                    self.setCurrentBlockState(1 if mark == '"""' else 2)
                    return
                start = close + 3
                continue
            if kind == 'name':
                name = found.group()
                look = (self.word if keyword.iskeyword(name) else self.made if name in ('heard', 'unwired')
                        else self.edge if name in self.bound_names() else self.library if name in self.known() else None)
                if look:
                    self.setFormat(span[0], span[1] - span[0], look)
            else:
                self.setFormat(span[0], span[1] - span[0], {'note': self.note, 'text': self.text,
                               'bound': self.bound, 'def': self.bound, 'number': self.number}[kind])


class _Gutter(QWidget):
    def __init__(self, editor):
        super().__init__(editor)
        self.editor = editor

    def sizeHint(self):
        return QSize(self.editor.gutter_width(), 0)

    def paintEvent(self, event):
        self.editor.paint_gutter(event)


class Source(QPlainTextEdit):
    save_wanted = Signal()
    edited = Signal()
    undo_wanted = Signal()
    redo_wanted = Signal()
    line_chosen = Signal(int)   # The line the user put the cursor on, by hand.

    def __init__(self, names=lambda: ()):
        super().__init__()
        self.names = names            # Gives the names that can be used where the text is.
        self.asset_names = lambda: []  # Gives the files asset("…") could read where the text is.
        self.own_undo = True          # False: undo is asked of the window, which also undoes canvas changes.
        self.problem_lines = {}       # Line number -> what is wrong there.
        self.node_lines = []          # (first, last) lines that belong to the node selected on the canvas.
        self.setFont(theme.mono(13))
        self.setLineWrapMode(QPlainTextEdit.NoWrap)
        self.setTabStopDistance(self.fontMetrics().horizontalAdvance(' ') * 4)
        self.setStyleSheet(f'QPlainTextEdit {{ background:{theme.GROUND}; border:0; border-radius:0; padding:0; }}')
        self.colors = _Colors(self.document(), lambda: self._known, lambda: self._bound)
        self._known, self._bound = set(), set()
        self.gutter = _Gutter(self)
        self.blockCountChanged.connect(self._fit_gutter)
        self.updateRequest.connect(self._scroll_gutter)
        self.cursorPositionChanged.connect(self._mark_lines)
        self.cursorPositionChanged.connect(self._cursor_moved)
        self.textChanged.connect(self._text_changed)
        self.completer = QCompleter(self)
        self.completer.setWidget(self)
        self.completer.setCaseSensitivity(Qt.CaseInsensitive)
        self.completer.setCompletionMode(QCompleter.PopupCompletion)
        self.completer.setModel(QStringListModel(self))
        self.completer.popup().setFont(theme.mono(12))
        self.completer.popup().setStyleSheet(
            f'background:{theme.RAISED}; border:1px solid #4b5b70; selection-background-color:#2c4a4e; padding:3px;')
        self.completer.activated.connect(self._complete)
        self._replacing = (0, 0)
        self._quiet = False
        self.form = None
        self._fit_gutter()

    # The text.

    def show_text(self, text, read_only=False, line=None):
        self._quiet = True
        self._known = set(self.names())
        self._bound = set(_BOUND.findall(text))
        if text != self.toPlainText():
            self.setPlainText(text)
        else:
            self.colors.rehighlight()
        self.setReadOnly(read_only)
        self._quiet = False
        if line:
            self.go_to(line)
        self._mark_lines()

    def set_text_keeping_place(self, text):
        """Show other text for the same file without losing the place of the cursor and the view."""
        if text == self.toPlainText():
            return
        place, view = self.textCursor().position(), self.verticalScrollBar().value()
        self._quiet = True
        self._known = set(self.names())
        self._bound = set(_BOUND.findall(text))
        self.setPlainText(text)
        cursor = self.textCursor()
        cursor.setPosition(min(place, len(text)))
        self.setTextCursor(cursor)
        self.verticalScrollBar().setValue(view)
        self._quiet = False
        self._mark_lines()

    def go_to(self, line, column=0):
        """Put the cursor on a line without that counting as the user choosing it."""
        block = self.document().findBlockByNumber(max(0, line - 1))
        cursor = QTextCursor(block)
        cursor.setPosition(block.position() + min(column, max(0, block.length() - 1)))
        was, self._quiet = self._quiet, True
        self.setTextCursor(cursor)
        self.centerCursor()
        self._quiet = was

    def show_lines(self, first, last):
        """Bring a run of lines into view, without moving the cursor."""
        bar = self.verticalScrollBar()
        if first - 1 < bar.value() or last > bar.value() + bar.pageStep() - 1:
            bar.setValue(max(0, first - 3))

    def mark_node(self, ranges):
        """Tint the lines of the node that is selected on the canvas: where it is placed, and its code."""
        self.node_lines = list(ranges)
        self._mark_lines()

    def _cursor_moved(self):
        if not self._quiet and self.hasFocus():
            self.line_chosen.emit(self.textCursor().blockNumber() + 1)

    def show_problems(self, lines):
        self.problem_lines = dict(lines)
        self._mark_lines()
        self.gutter.update()

    def _text_changed(self):
        if not self._quiet:
            bound = set(_BOUND.findall(self.toPlainText()))
            if bound != self._bound:
                self._bound = bound
                self._quiet = True
                self.colors.rehighlight()
                self._quiet = False
            self.edited.emit()

    # Lines and their numbers.

    def gutter_width(self):
        return 16 + self.fontMetrics().horizontalAdvance('9') * max(2, len(str(self.blockCount())))

    def _fit_gutter(self, *_):
        self.setViewportMargins(self.gutter_width(), 6, 6, 0)

    def _scroll_gutter(self, rect, moved):
        if moved:
            self.gutter.scroll(0, moved)
        else:
            self.gutter.update(0, rect.y(), self.gutter.width(), rect.height())

    def resizeEvent(self, event):
        super().resizeEvent(event)
        area = self.contentsRect()
        self.gutter.setGeometry(QRect(area.left(), area.top(), self.gutter_width(), area.height()))

    def paint_gutter(self, event):
        painter = QPainter(self.gutter)
        painter.fillRect(event.rect(), QColor(theme.GROUND))
        painter.setFont(self.font())
        block = self.firstVisibleBlock()
        top = self.blockBoundingGeometry(block).translated(self.contentOffset()).top() + 6
        current = self.textCursor().blockNumber()
        while block.isValid() and top <= event.rect().bottom():
            height = self.blockBoundingRect(block).height()
            if block.isVisible() and top + height >= event.rect().top():
                number = block.blockNumber() + 1
                wrong = number in self.problem_lines
                painter.setPen(QColor(theme.RED if wrong else theme.MUTED if block.blockNumber() == current else '#465368'))
                painter.drawText(0, int(top), self.gutter.width() - 8, int(height), Qt.AlignRight | Qt.AlignVCenter,
                                 str(number))
            block = block.next()
            top += height

    def _mark_lines(self):
        marks = []
        for first, last in self.node_lines:
            for number in range(first, last + 1):
                block = self.document().findBlockByNumber(number - 1)
                if block.isValid():
                    tint = QTextEdit.ExtraSelection()
                    tint.format.setBackground(QColor('#182b2c'))
                    tint.format.setProperty(QTextFormat.FullWidthSelection, True)
                    tint.cursor = QTextCursor(block)
                    marks.append(tint)
        if not self.isReadOnly():
            here = QTextEdit.ExtraSelection()
            here.format.setBackground(QColor('#161c26'))
            here.format.setProperty(QTextFormat.FullWidthSelection, True)
            here.cursor = self.textCursor()
            here.cursor.clearSelection()
            marks.append(here)
        for number in self.problem_lines:
            block = self.document().findBlockByNumber(number - 1)
            if block.isValid():
                wrong = QTextEdit.ExtraSelection()
                wrong.format.setBackground(QColor('#33202a'))
                wrong.format.setProperty(QTextFormat.FullWidthSelection, True)
                wrong.cursor = QTextCursor(block)
                marks.append(wrong)
        self.setExtraSelections(marks)
        self.gutter.update()

    # Typing.

    def keyPressEvent(self, event):
        popup = self.completer.popup()
        if popup.isVisible() and event.key() in (Qt.Key_Return, Qt.Key_Enter, Qt.Key_Tab, Qt.Key_Escape, Qt.Key_Backtab):
            event.ignore()   # The list takes these.
            return
        if event.key() == Qt.Key_S and event.modifiers() == Qt.ControlModifier:
            self.save_wanted.emit()
            return
        if not self.own_undo and (event.matches(QKeySequence.Undo) or event.matches(QKeySequence.Redo)):
            (self.undo_wanted if event.matches(QKeySequence.Undo) else self.redo_wanted).emit()
            return
        asked = event.key() == Qt.Key_Space and event.modifiers() == Qt.ControlModifier
        if self.isReadOnly():
            return super().keyPressEvent(event)
        if event.key() == Qt.Key_Tab and not asked:
            self.insertPlainText('    ')
            return
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            line = self.textCursor().block().text()[:self.textCursor().positionInBlock()]
            indent = len(line) - len(line.lstrip(' '))
            super().keyPressEvent(event)
            self.insertPlainText(' ' * (indent + (4 if line.rstrip().endswith((':', '(', '[', '{')) else 0)))
            return
        if not asked:
            super().keyPressEvent(event)
        if asked or event.text().isidentifier() or event.text() in ('.', '"', "'", '/', '-') or (
                popup.isVisible() and event.key() == Qt.Key_Backspace):
            self._offer(asked)
        else:
            popup.hide()

    def _offer(self, asked=False):
        cursor = self.textCursor()
        before = cursor.block().text()[:cursor.positionInBlock()]
        words, typed = self.words_for(before)
        if words is None or (not typed and not asked and not before.endswith(('.', '"', "'"))):
            self.completer.popup().hide()
            return
        fitting = [word for word in words if word.lower().startswith(typed.lower())] or \
                  [word for word in words if typed.lower() in word.lower()]
        if not fitting or fitting == [typed]:
            self.completer.popup().hide()
            return
        self._replacing = (cursor.position() - len(typed), cursor.position())
        self.completer.model().setStringList(fitting)
        self.completer.setCompletionPrefix('')
        place = self.cursorRect()
        place.setWidth(min(420, self.completer.popup().sizeHintForColumn(0) + 30))
        place.translate(self.gutter_width(), 6)
        self.completer.complete(place)
        self.completer.popup().setCurrentIndex(self.completer.completionModel().index(0, 0))

    def words_for(self, before):
        """(what could come here, what of it is typed) for the text of the line before the cursor."""
        in_model = re.search(r'\bModel\(\s*["\']([^"\']*)$', before)
        if in_model:
            return list(MODELS), in_model.group(1)
        choice = re.search(r'\b(effort|tier)\s*=\s*["\']([^"\']*)$', before)
        if choice:
            return list(prelude.Model.CHOICES[choice.group(1)]), choice.group(2)
        asset = re.search(r'\basset\(\s*["\']([^"\']*)$', before)
        if asset:
            return self.asset_names(), asset.group(1)
        if re.search(r'["\'][^"\']*$', before) and before.count('"') % 2 | before.count("'") % 2:
            return None, ''
        part = re.search(r'\b\w+\.(\w*)$', before)
        if part:
            return ENVELOPE_PARTS, part.group(1)
        argument = re.search(r'\bModel\([^()]*,\s*(\w*)$', before)
        if argument:
            return ['effort=', 'tier=', 'thinking='], argument.group(1)
        word = re.search(r'([A-Za-z_]\w*)$', before)
        return sorted(set(self.names()) | {'heard', 'unwired'}) + keyword.kwlist, word.group(1) if word else ''

    def _complete(self, word):
        cursor = self.textCursor()
        cursor.setPosition(self._replacing[0])
        cursor.setPosition(self._replacing[1], QTextCursor.KeepAnchor)
        cursor.insertText(word)
        self.setTextCursor(cursor)

    # The form.

    def mouseDoubleClickEvent(self, event):
        position = self.cursorForPosition(event.position().toPoint()).position()
        found = find_call(self.toPlainText(), position)
        if found and not self.isReadOnly():
            self.open_form(found, event.globalPosition().toPoint())
            return
        super().mouseDoubleClickEvent(event)

    def open_form(self, found, where):
        start, end, made, values = found
        self._span = [start, end]
        self.form = ModelForm(made, values, self)
        self.form.chosen.connect(self._write_form)
        theme.place_on_screen(self.form, where.x() - 30, where.y() + 16)
        self.form.show()

    def _write_form(self, text):
        cursor = self.textCursor()
        cursor.setPosition(self._span[0])
        cursor.setPosition(self._span[1], QTextCursor.KeepAnchor)
        cursor.insertText(text)
        self._span[1] = self._span[0] + len(text)
