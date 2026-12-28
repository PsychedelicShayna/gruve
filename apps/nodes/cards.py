"""The small cards that open where someone points: adding a node, a rule, a model, or a value.

Each opens on the thing that it changes and closes again. None of them is part of the window.
"""
import ast
from pathlib import Path
import re
import shlex

from PySide6.QtCore import QPoint, QRect, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QPainter
from PySide6.QtWidgets import (QApplication, QButtonGroup, QFrame, QHBoxLayout, QLabel, QLineEdit, QListWidget,
                               QListWidgetItem, QPlainTextEdit, QPushButton, QStyledItemDelegate, QStyle, QVBoxLayout)

from ...shape.nodes.dictation import find_launcher
from ...shape.nodes.models import CATALOG, EFFORTS, TIERS
from ...shape.nodes.tuples import RULES
from . import look

GAP = 8
ONLY, APART = 'only', 'apart'  # What a RuleCard offers besides the rules.


class Card(QFrame):
    closed = Signal()
    is_left = False  # Whether it closed because someone went on elsewhere, who should then stay there.

    def __init__(self, parent, width=320):
        super().__init__(parent, objectName='card')
        self.setFixedWidth(width)
        self.setFocusPolicy(Qt.StrongFocus)
        self.box = QVBoxLayout(self)
        self.box.setContentsMargins(10, 10, 10, 10)
        self.box.setSpacing(6)

    def add_title(self, text, note=''):
        title = QLabel(text)
        title.setFont(look.sans(14, 600))
        self.box.addWidget(title)
        if note:
            words = QLabel(note, wordWrap=True)
            words.setStyleSheet(f'color: {look.MUTED}; font-size: 13px')
            self.box.addWidget(words)

    def open_at(self, point, beside=None):
        """Open at a point of the parent, but never outside of it, and if possible not over what it is about."""
        self.adjustSize()
        room = self.parentWidget().rect().adjusted(GAP, GAP, -GAP, -GAP)
        places = [point]
        if beside:
            places += [
                QPoint(beside.right() + 2 * GAP, beside.top()),
                QPoint(beside.left() - self.width() - 2 * GAP, beside.top()),
                QPoint(beside.left(), beside.bottom() + 2 * GAP),
                QPoint(beside.left(), beside.top() - self.height() - 2 * GAP),
            ]

        def fit(place):
            x = min(max(place.x(), room.left()), room.right() - self.width())
            y = max(room.top(), min(place.y(), room.bottom() - self.height()))
            return QRect(int(x), int(y), self.width(), self.height())

        found = [fit(place) for place in places]
        free = [rect for rect in found if not beside or not rect.intersects(beside)]
        self.move((free or found)[0].topLeft())
        self.show()
        self.raise_()
        self.setFocus()
        QApplication.instance().focusChanged.connect(self._see_focus)

    def _see_focus(self, _, now):
        if now and now.window() is self.window() and now is not self and not self.isAncestorOf(now):
            if not self.isHidden() and not self.would_lose():
                self.is_left = True
                self.close_card()

    def would_lose(self):
        """Whether something was typed that is not kept yet."""
        return False

    def close_card(self):
        if not self.isHidden():
            self.hide()
            self.closed.emit()
            self.deleteLater()

    def keyPressEvent(self, event):
        if event.key() == Qt.Key_Escape:
            self.close_card()
        event.accept()  # A key that a card has no use for is not one for the canvas below it.


class Lines(QStyledItemDelegate):
    """A row with a sign, a name, a note at the right, and a sentence below."""

    def __init__(self, parent, height=44):
        super().__init__(parent)
        self.height = height

    def sizeHint(self, option, index):
        return QSize(200, 24 if index.data(Qt.UserRole + 3) else self.height)

    def paint(self, painter, option, index):
        painter.save()
        painter.setRenderHint(QPainter.Antialiasing)
        rect = option.rect
        kind, headline, note = (index.data(Qt.UserRole + step) or '' for step in range(1, 4))
        if note == 'group':
            painter.setFont(look.sans(12, 500))
            painter.setPen(look.color(look.FAINT))
            painter.drawText(rect.adjusted(6, 4, 0, 0), Qt.AlignVCenter, index.data())
            painter.restore()
            return
        if option.state & QStyle.State_Selected or option.state & QStyle.State_MouseOver:
            painter.setPen(Qt.NoPen)
            painter.setBrush(look.color('#2c3f57' if option.state & QStyle.State_Selected else '#222e3e'))
            painter.drawRoundedRect(rect.adjusted(1, 1, -1, -1), 7, 7)
        tone = {'act': look.MINT, 'circuit': look.SKY, 'chosen': look.MINT}.get(
            kind, look.GOLD if kind in (*RULES, 'within') else look.MUTED
        )
        top = rect.top() + (6 if headline else (rect.height() - 20) / 2)
        look.draw_glyph(painter, {'chosen': 'done'}.get(kind, kind), QRectF(rect.left() + 8, top + 2, 16, 16), tone)
        painter.setFont(look.sans(14, 500))
        painter.setPen(look.color(look.INK))
        painter.drawText(QRectF(rect.left() + 34, top, rect.width() - 44, 20), Qt.AlignVCenter, index.data())
        painter.setFont(look.sans(12))
        painter.setPen(look.color(look.MUTED))
        aside = index.data(Qt.UserRole + 4) or ''
        painter.drawText(QRectF(rect.left() + 34, top, rect.width() - 44, 20), Qt.AlignVCenter | Qt.AlignRight, aside)
        if headline:
            text = look.shorten(headline, look.sans(12), rect.width() - 44)
            painter.drawText(QRectF(rect.left() + 34, top + 18, rect.width() - 44, 18), Qt.AlignVCenter, text)
        painter.restore()


def add_line(rows, name, kind='', headline='', data=None, group=False, aside=''):
    item = QListWidgetItem(name)
    item.setData(Qt.UserRole, data)
    item.setData(Qt.UserRole + 1, kind)
    item.setData(Qt.UserRole + 2, headline)
    item.setData(Qt.UserRole + 3, 'group' if group else None)
    item.setData(Qt.UserRole + 4, aside)
    if group:
        item.setFlags(Qt.NoItemFlags)
    if headline:
        item.setToolTip(headline)
    rows.addItem(item)
    return item


class Rows(QListWidget):
    """A list that is as high as what is in it, up to a limit."""

    def __init__(self, height=44, most=340):
        super().__init__()
        self.most = most
        self.setItemDelegate(Lines(self, height))
        self.setMouseTracking(True)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)

    def fit(self):
        height = sum(self.sizeHintForRow(row) for row in range(self.count())) + 4
        self.setFixedHeight(min(self.most, height))
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff if height <= self.most else Qt.ScrollBarAsNeeded)

    def step(self, by):
        row = self.currentRow()
        for _ in range(self.count()):
            row = (row + by) % self.count()
            if self.item(row).flags() & Qt.ItemIsSelectable:
                self.setCurrentRow(row)
                return


def find_kind(known):
    face = known.face
    return face.name if face.is_rule else 'circuit' if face.is_drawn else 'act' if not face.outputs else 'node'


TITLES = {'words.py': 'Words', 'models.py': 'Models', 'acts.py': 'Effects', 'rules.py': 'Where wires meet'}


def group_nodes(nodes):
    """Nodes by what they are for, as [(title, nodes), ...]: first those of the person."""
    groups = {'My nodes': [known for known in nodes if not known.is_library]}
    for file, title in TITLES.items():
        groups[title] = [known for known in nodes if known.is_library and known.path.name == file]
    return [(title, found) for title, found in groups.items() if found]


class AddCard(Card):
    """Type a few letters, press Enter. What is not there yet can be made on the spot."""

    chosen = Signal(object)       # a Known
    wanted = Signal(str, bool)    # a name, and whether the new node is code

    def __init__(self, parent, nodes, note=''):
        super().__init__(parent, 360)
        self.nodes = nodes
        self.search = QLineEdit(placeholderText='Add a node…')
        self.search.setAccessibleName('Find a node to add')
        self.search.textChanged.connect(self._fill)
        self.search.installEventFilter(self)
        self.box.addWidget(self.search)
        if note:
            words = QLabel(note)
            words.setStyleSheet(f'color: {look.MUTED}; font-size: 12px')
            self.box.addWidget(words)
        self.rows = Rows(42, 330)
        self.rows.itemClicked.connect(self._take)
        self.box.addWidget(self.rows)
        self.setFocusProxy(self.search)
        self._fill('')

    def _fill(self, typed):
        self.rows.clear()
        typed = typed.strip().lower()
        words = typed.split()

        def rank(known):
            name = known.face.name.lower()
            text = f'{name} {known.face.doc.lower()}'
            if not all(word in text for word in words):
                return None
            return 0 if name.startswith(typed) else 1 if typed in name else 2

        if typed:
            found = [(rank(known), known) for known in self.nodes]
            found = sorted((item for item in found if item[0] is not None), key=lambda item: item[0])
            groups = [('', [known for _, known in found])]
        else:
            groups = group_nodes(self.nodes)
        for title, nodes in groups:
            if title:
                add_line(self.rows, title, group=True)
            for known in nodes:
                aside = '' if known.module == 'gruve' else known.module.partition('.')[2].replace('.', '/')
                add_line(self.rows, known.face.name, find_kind(known), known.face.headline, known, aside=aside)
        if typed:
            name = to_name(typed).replace('.', '_').replace('/', '_')
            if name.isidentifier() and not any(known.face.name == name for known in self.nodes):
                add_line(self.rows, f'New node “{name}”', 'function', 'Write what it does in Python', (name, True))
                add_line(
                    self.rows, f'New node “{name}” made of nodes', 'circuit', 'Draw what is inside it', (name, False)
                )
        self.rows.fit()
        self.rows.setCurrentRow(-1)
        self.rows.step(1)
        self.adjustSize()

    def _take(self, item):
        data = item.data(Qt.UserRole)
        if data is None:
            return
        self.close_card()
        if isinstance(data, tuple):
            self.wanted.emit(*data)
        else:
            self.chosen.emit(data)

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress:
            key = event.key()
            if key in (Qt.Key_Down, Qt.Key_Up):
                self.rows.step(1 if key == Qt.Key_Down else -1)
                return True
            if key in (Qt.Key_Return, Qt.Key_Enter, Qt.Key_Tab):
                if self.rows.currentItem():
                    self._take(self.rows.currentItem())
                return True
            if key == Qt.Key_Escape:
                self.close_card()
                return True
        return False


class RuleCard(Card):
    """What happens where wires meet. The words are those of the library itself."""

    chosen = Signal(str)
    moved = Signal(int, int)
    only_wanted = Signal()
    apart_wanted = Signal()

    def __init__(self, parent, shelf, rule, ends, target, new=None, can_part=False):
        super().__init__(parent, 500)
        self.add_title(f'{len(ends)} wires reach {target}' if len(ends) > 1 else f'What reaches {target}')
        self.rows = Rows(44, 400)
        if new and len(ends) > 1:
            add_line(self.rows, f'Only {new}', 'node', 'Take off what led here before', ONLY, aside='0')
        for number, name in enumerate(RULES, 1):
            item = add_line(self.rows, name, name, shelf.library[name].face.headline, name, aside=str(number))
            if name == (rule or 'queue'):
                self.rows.setCurrentItem(item)
        if can_part and len(ends) > 1:
            add_line(self.rows, 'All of them, each under its own name', 'circuit',
                     'For another graph that uses this one as a node, and wires them apart', APART)
        self.rows.fit()
        self.rows.itemClicked.connect(lambda item: self._choose(item.data(Qt.UserRole)))
        self.box.addWidget(self.rows)
        self.setFocusProxy(self.rows)
        self.rows.installEventFilter(self)
        if rule in ('prefer', 'every') and len(ends) > 1:
            self.add_title('In this order')
            for place, end in enumerate(ends):
                line = QHBoxLayout()
                label = QLabel(f'{place + 1}   {end}', objectName='code')
                line.addWidget(label, 1)
                for sign, by, words in ('↑', -1, 'earlier'), ('↓', 1, 'later'):
                    button = QPushButton(sign, objectName='quiet', enabled=0 <= place + by < len(ends))
                    button.setAccessibleName(f'Move {end} {words}')
                    button.clicked.connect(lambda _=False, place=place, by=by: self.moved.emit(place, place + by))
                    line.addWidget(button)
                self.box.addLayout(line)

    def _choose(self, name):
        self.close_card()
        if name in (ONLY, APART):
            (self.only_wanted if name == ONLY else self.apart_wanted).emit()
        else:
            self.chosen.emit(name)

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress:
            if event.text() == '0' and self.rows.item(0).data(Qt.UserRole) == ONLY:
                self._choose(ONLY)
                return True
            if event.text() in tuple('12345'):
                self._choose(RULES[int(event.text()) - 1])
                return True
            if event.key() in (Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space) and self.rows.currentItem():
                self._choose(self.rows.currentItem().data(Qt.UserRole))
                return True
        return False


def read_model(text):
    """The parts of Model(...) as they are written, or None if it is written some other way."""
    try:
        call = ast.parse(text, mode='eval').body
    except SyntaxError:
        return None
    if not isinstance(call, ast.Call) or getattr(call.func, 'id', '') != 'Model':
        return None
    values = [
        *zip(('name', 'provider', 'effort', 'tier'), call.args),
        *((item.arg, item.value) for item in call.keywords),
    ]
    if not all(isinstance(value, ast.Constant) for _, value in values):
        return None
    return {'name': 'claude-haiku-5-5', 'provider': '', 'effort': 'low', 'tier': 'priority',
            **{name: value.value for name, value in values}}


def write_model(name, provider='', effort='low', tier='priority'):
    known = next((item[0] for item in CATALOG if item[1] == name), '')
    words = [repr(name)]
    if provider and provider != known:
        words.append(f'provider={provider!r}')
    if effort != 'low':
        words.append(f'effort={effort!r}')
    if tier != 'priority':
        words.append(f'tier={tier!r}')
    return f'Model({", ".join(words)})'


class ModelCard(Card):
    """Picks what stands in Model(...). It writes a constructor that the library knows, and nothing else."""

    chosen = Signal(str)

    def __init__(self, parent, text):
        super().__init__(parent, 340)
        self.now = read_model(text) or read_model('Model()')
        self.add_title('Model')
        self.rows = Rows(30, 400)
        for provider in dict.fromkeys(item[0] for item in CATALOG):
            add_line(
                self.rows,
                {'anthropic': 'Anthropic', 'openai': 'OpenAI', 'openrouter': 'OpenRouter'}[provider],
                group=True,
            )
            for _, name, known_for in (item for item in CATALOG if item[0] == provider):
                item = add_line(
                    self.rows, name, 'chosen' if name == self.now['name'] else '', '', (provider, name), aside=known_for
                )
                if name == self.now['name']:
                    self.rows.setCurrentItem(item)
        self.rows.fit()
        self.rows.itemClicked.connect(self._choose)
        self.rows.installEventFilter(self)
        self.box.addWidget(self.rows)
        self._add_choice('Effort', 'effort', EFFORTS)
        self._add_choice('Tier', 'tier', TIERS)
        self.words = QLabel(write_model(**self.now), objectName='code')
        self.words.setWordWrap(True)
        self.words.setStyleSheet(f'color: {look.MINT}; padding-top: 4px')
        self.box.addWidget(self.words)
        self.setFocusProxy(self.rows)

    def _add_choice(self, title, name, values):
        line = QHBoxLayout()
        line.setSpacing(4)
        label = QLabel(title)
        label.setStyleSheet(f'color: {look.MUTED}; font-size: 13px')
        label.setFixedWidth(44)
        line.addWidget(label)
        group = QButtonGroup(self)
        for value in values:
            button = QPushButton(value, checkable=True, checked=value == self.now[name])
            button.setStyleSheet('padding: 4px 7px; font-size: 13px')
            button.setAccessibleName(f'{title}: {value}')
            button.clicked.connect(lambda _=False, value=value: self._set(name, value))
            group.addButton(button)
            line.addWidget(button, 1)
        self.box.addLayout(line)

    def _set(self, name, value):
        self.now[name] = value
        self.words.setText(write_model(**self.now))
        self.chosen.emit(write_model(**self.now))

    def _choose(self, item):
        if item.data(Qt.UserRole):
            self.now['provider'], name = item.data(Qt.UserRole)
            for row in range(self.rows.count()):
                other = self.rows.item(row)
                other.setData(Qt.UserRole + 1, 'chosen' if other is item else '')
            self._set('name', name)

    def eventFilter(self, watched, event):
        """A click leaves it open for the effort and the tier. Enter is the end of it."""
        if event.type() == event.Type.KeyPress and event.key() in (Qt.Key_Return, Qt.Key_Enter):
            item = self.rows.currentItem()
            if item and item.data(Qt.UserRole) != (self.now['provider'], self.now['name']):
                self._choose(item)
            self.close_card()
            return True
        return False


class ValueCard(Card):
    """Writes one value. Text is written as text, and anything else as Python."""

    chosen = Signal(str)

    def __init__(self, parent, name, text, default='', kind='', files=(), headline=''):
        super().__init__(parent, 380)
        self.default = default
        value = self._find_text(text)
        # Words may go here, but what stands here is the name of some that are written elsewhere.
        self.is_unset = value is None and 'str' in kind and text == default != ''
        if self.is_unset:
            value = ''
        self.is_text = value is not None or 'str' in kind and not text or not text and not default
        self.add_title(name, headline)
        self.field = QPlainTextEdit(objectName='say' if self.is_text else 'code')
        self.field.setPlainText(value if value is not None else text)
        self.field.setPlaceholderText(default if self.is_unset else '')
        self.field.setAccessibleName(name)
        self.field.setFixedHeight(70 if self.is_text else 38)
        self.field.installEventFilter(self)
        self.box.addWidget(self.field)
        hint = QLabel('Enter to keep · Shift+Enter for a new line' if self.is_text else 'A Python value. Enter to keep')
        hint.setStyleSheet(f'color: {look.FAINT}; font-size: 12px')
        line = QHBoxLayout()
        line.addWidget(hint, 1)
        if default and text != default:
            reset = QPushButton('Default', objectName='quiet')
            reset.setToolTip(default)
            reset.clicked.connect(lambda: self._keep(''))
            line.addWidget(reset)
        self.box.addLayout(line)
        if files:
            self.add_title('Or take it from a file')
            self.rows = Rows(28, 150)
            for file in files:
                add_line(self.rows, file, 'text', '', file)
            self.rows.fit()
            self.rows.itemClicked.connect(lambda item: self._keep(f'Text({item.data(Qt.UserRole)!r})'))
            self.rows.itemActivated.connect(lambda item: self._keep(f'Text({item.data(Qt.UserRole)!r})'))
            self.box.addWidget(self.rows)
        self.setFocusProxy(self.field)
        self.field.selectAll()

    @staticmethod
    def _find_text(text):
        try:
            value = ast.literal_eval(text)
        except (ValueError, SyntaxError):
            return None
        return value if isinstance(value, str) else None

    def would_lose(self):
        return self.field.document().isModified()

    def _keep(self, text):
        self.close_card()
        self.chosen.emit(text)

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress:
            if event.key() in (Qt.Key_Return, Qt.Key_Enter) and not event.modifiers() & Qt.ShiftModifier:
                text = self.field.toPlainText()
                self._keep('' if self.is_unset and not text else repr(text) if self.is_text else text.strip())
                return True
            if event.key() == Qt.Key_Escape:
                self.close_card()
                return True
        return False


class PickCard(Card):
    """One of a few things, found by typing: where a wire should go, or which value to change."""

    chosen = Signal(object)

    def __init__(self, parent, title, items):
        """`items` are (name, sign, note, data)."""
        super().__init__(parent, 320)
        self.items = items
        self.add_title(title)
        self.search = QLineEdit()
        self.search.setAccessibleName(title)
        self.search.textChanged.connect(self._fill)
        self.search.installEventFilter(self)
        self.box.addWidget(self.search)
        self.rows = Rows(28, 300)
        self.rows.itemClicked.connect(self._take)
        self.box.addWidget(self.rows)
        self.setFocusProxy(self.search)
        self._fill('')

    def _fill(self, typed):
        self.rows.clear()
        for name, sign, note, data in self.items:
            if all(word in f'{name} {note}'.lower() for word in typed.lower().split()):
                add_line(self.rows, name, sign, '', data, aside=note)
        self.rows.fit()
        self.rows.step(1)
        self.adjustSize()

    def _take(self, item):
        data = item.data(Qt.UserRole)
        self.close_card()
        self.chosen.emit(data)

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress:
            if event.key() in (Qt.Key_Down, Qt.Key_Up, Qt.Key_Tab):
                self.rows.step(-1 if event.key() == Qt.Key_Up else 1)
                return True
            if event.key() in (Qt.Key_Return, Qt.Key_Enter):
                if self.rows.currentItem():
                    self._take(self.rows.currentItem())
                return True
        return False


def to_name(text):
    """A name as it may have been dictated, as one that code can use: “Quick race.” is Quick_race."""
    return re.sub(r'[^\w./]+', '_', text.strip(' .,!?\n')).strip('_')


class NameCard(Card):
    """Asks for one name."""

    chosen = Signal(str)

    def __init__(self, parent, title, text='', note='', button='Keep'):
        super().__init__(parent, 320)
        self.add_title(title, note)
        self.field = QLineEdit(text, objectName='code')
        self.field.setAccessibleName(title)
        self.field.returnPressed.connect(self._keep)
        self.field.selectAll()
        line = QHBoxLayout()
        line.addWidget(self.field, 1)
        go = QPushButton(button, objectName='go')
        go.clicked.connect(self._keep)
        line.addWidget(go)
        self.box.addLayout(line)
        self.setFocusProxy(self.field)

    def would_lose(self):
        return self.field.isModified()

    def _keep(self):
        if text := to_name(self.field.text()):
            self.close_card()
            self.chosen.emit(text)


class DictationCard(Card):
    """What it takes to use a post-processor while dictating, and how to stop. Nothing happens before a click."""

    wanted = Signal(str)  # use, add, stop or remove

    def __init__(self, parent, dictation, target, name, used, before, is_unsaved):
        """`name` is what it is called in the menu of GRUVE if it is there, `used` what GRUVE uses now, and `before`
        what it goes back to.
        """
        super().__init__(parent, 440)
        file, _, node = target.rpartition(':')
        title = Path(file).name if node == Path(file).stem else f'{node} in {Path(file).name}'
        if not dictation.is_there:
            self.add_title(f'Use {title} while you dictate', 'GRUVE has no settings on this computer yet. Start it '
                           f'once, and it can be used from here. They would be in {dictation.root}.')
        elif name and name == used:
            self.add_title(f'GRUVE uses {title} for what you dictate',
                           'What comes out of it goes into your window. If it fails, nothing is pasted, and your words '
                           'are in the history of GRUVE. What you save here counts from the next dictation on. If you '
                           f'stop, GRUVE goes back to {before or "your words as you say them"}.')
            self._add_buttons(('Stop using it', 'stop', ''), ('Take it out of the menu', 'remove', 'quiet'))
        else:
            now = f'Now it uses {used}.' if used else 'Now it uses your words as you say them.'
            self.add_title(f'Use {title} while you dictate',
                           f'GRUVE then gives it what you say, and puts what comes out into your window. {now}')
            use = 'Save and use it' if is_unsaved else 'Use it'
            self._add_buttons((use, 'use', 'go'), ('Take it out of the menu', 'remove', 'quiet') if name else (
                'Only put it into the menu', 'add', ''))
            self._say(f'It is in the menu as {name}.' if name else 'This adds a file to '
                      f'{shorten_home(dictation.root / "presets")}, and changes nothing else that is there.')
        self.add_title('From a shell')
        line = f'{shlex.quote(find_launcher())} run {shlex.quote(target)}'
        words = QLabel(f'… | {shorten_home(line)}', objectName='code', wordWrap=True)
        row = QHBoxLayout()
        row.addWidget(words, 1)
        copy = QPushButton('Copy', objectName='quiet')
        copy.clicked.connect(lambda: (QApplication.clipboard().setText(line), copy.setText('Copied')))
        row.addWidget(copy)
        self.box.addLayout(row)
        self._say('Words in on stdin, the result on stdout. It does all that the graph says, also asking models.')

    def _say(self, text):
        words = QLabel(text, wordWrap=True)
        words.setStyleSheet(f'color: {look.FAINT}; font-size: 12px')
        self.box.addWidget(words)

    def _add_buttons(self, *buttons):
        row = QHBoxLayout()
        for text, what, kind in buttons:
            button = QPushButton(text, objectName=kind)
            button.clicked.connect(lambda _=False, what=what: (self.close_card(), self.wanted.emit(what)))
            row.addWidget(button)
        row.addStretch(1)
        self.box.addLayout(row)


def shorten_home(path):
    return str(path).replace(f'{Path.home()}/', '~/')
