"""The window: the folder at the left, the canvas in the middle, and the code of it at the right.

It holds the files that are open and passes on what happens in one part to the others. The canvas and
the code show one document, so there is nothing to bring in step.
"""
import ast
from pathlib import Path
from typing import NamedTuple

from PySide6.QtCore import QEvent, QPoint, QPointF, QSize, Qt, QTimer
from PySide6.QtGui import QKeySequence, QPainter, QShortcut
from PySide6.QtWidgets import (QApplication, QHBoxLayout, QLabel, QMenu, QPushButton, QSplitter, QToolButton,
                               QVBoxLayout, QWidget)

from ...shape.nodes.loading import ENDINGS, CannotLoad
from ...shape.nodes.shelf import LIBRARY, CannotDo
from ..editor import EditorServices
from . import look
from .about import About
from .bench import Bench
from .canvas import Canvas
from .cards import AddCard, Card, ModelCard, NameCard, read_model
from .document import Document
from .folder import Folder, find_main
from .source import Source

KEYS = (
    (
        'Add',
        (
            ('A  or  Tab', 'Add a node after the selected one, or into the selected wire'),
            ('Drag from a ring', 'Draw a wire. Let go anywhere to add a node there'),
            ('W', 'Lead a wire from the selected node, without the mouse'),
            ('Double-click', 'Add a node here, or open the one under it'),
            ('Ctrl+G', 'Make one node of the selected ones'),
            ('Ctrl+D', 'Another copy'),
        ),
    ),
    (
        'Go',
        (
            ('Arrow keys', 'Select the next node that way'),
            ('Enter', 'Go inside, or to its code'),
            ('Esc', 'Go out again'),
            ('F', 'Show everything'),
            ('T', 'Arrange everything'),
            ('Ctrl+P', 'Open any node by name'),
        ),
    ),
    (
        'Change',
        (
            ('Click a value  or  V', 'Change it'),
            ('Click a gold word  or  M', 'Choose what happens where wires meet'),
            ('Drag a wire off its ring', 'Put it somewhere else, or let it go'),
            ('F2', 'Name a wire'),
            ('Del', 'Remove'),
            ('Ctrl+Z,  Ctrl+Shift+Z', 'Undo and redo, for the canvas and the code'),
        ),
    ),
    (
        'Try',
        (
            ('Ctrl+Enter', 'Rehearse. Nothing leaves this computer'),
            ('Ctrl+S', 'Save'),
            ('F12 in the code', 'Open what is at the cursor, or choose its model'),
            ('F6', 'Next part of the window'),
        ),
    ),
)


class Level(NamedTuple):
    """Something that is open: a node in a file, and which part of the one before it that is."""
    path: Path
    name: str
    part: str = ''


class Orb(QWidget):
    def __init__(self):
        super().__init__()
        self.setFixedSize(QSize(40, 34))
        self.turn = .1
        self.timer = QTimer(self, interval=33)
        self.timer.timeout.connect(self._move)

    def _move(self):
        self.turn = (self.turn + .012) % 1
        self.update()

    def paintEvent(self, event):
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)
        look.draw_orb(painter, QPointF(20, 17), 17, self.turn)


def find_effects(shelf, path, name, seen=None):
    """What can happen outside if this runs for real, as sentences. It looks into every node that it can read."""
    seen = set() if seen is None else seen
    if (path, name) in seen:
        return []
    seen.add((path, name))
    try:
        drawing, known = shelf.draw(path, name), shelf.names(path)
    except (SyntaxError, CannotLoad):
        return []
    if not drawing:
        return [f'Your own code runs: {name}'] if not path.is_relative_to(LIBRARY) else []
    found = []
    for part in drawing.parts:
        owner = known.get(part.calls)
        if not owner:
            continue
        values = {setting.name: setting.value for setting in owner.face.settings}
        values |= {socket.name: socket.value for socket in part.sockets if socket.value}
        if owner.is_library:
            details = (
                f' to {ast.literal_eval(values["file"])}'
                if part.calls == 'append' and values.get('file', '')[:1] in '\'"'
                else ''
            )
            if not owner.face.outputs:
                found.append(
                    {
                        'paste': 'Text is pasted into the window in front',
                        'type_out': 'Text is typed into the window in front',
                        'copy': 'The clipboard is replaced',
                        'append': f'Text is added{details}',
                        'speak': 'Text is read out loud',
                        'show': 'A notification is shown',
                    }.get(owner.face.name, owner.face.name)
                )
            for value in values.values():
                if model := read_model(value) if value.startswith('Model(') else None:
                    found.append(f'Your words are sent to {model["name"]}')
        if not owner.is_library or owner.face.is_drawn:
            found += find_effects(shelf, owner.path, owner.face.name, seen)
    return list(dict.fromkeys(found))


class Window(QWidget):
    def __init__(self, shelf):
        super().__init__(objectName='window')
        self.shelf = shelf
        self.documents, self.levels = {}, []
        self.setWindowTitle('Post-processors')
        self.setStyleSheet(look.STYLE)
        room = self.screen().availableGeometry()
        self.resize(min(1840, max(1100, room.width() * 15 // 16)), min(1100, max(700, room.height() * 15 // 16)))
        self.services = EditorServices(libraries={'gruve': LIBRARY, 'mine': shelf.home}, parent=self)
        self.folder, self.canvas, self.bench = Folder(shelf), Canvas(), Bench()
        self.source, self.about = Source(self.services), About()
        self.bench.command = self._find_command
        self.card = None
        self._lay_out()
        self._connect()
        self.pretend = shelf.recall('pretend')
        self.state = shelf.recall('state')
        self.message = QLabel(self)
        self.message.hide()
        self.message_end = QTimer(self, singleShot=True)
        self.message_end.timeout.connect(self.message.hide)
        if words := self.state.get('said'):
            self.bench.words.setPlainText(words)
        self.folder.in_use = self.state.get('in_use', '')
        self.folder.refresh()
        QTimer.singleShot(0, self.services.prepare)

    def _lay_out(self):
        bar = QWidget(objectName='bar')
        row = QHBoxLayout(bar)
        row.setContentsMargins(10, 6, 12, 6)
        row.setSpacing(8)
        self.orb = Orb()
        row.addWidget(self.orb)
        self.crumbs = QHBoxLayout()
        self.crumbs.setSpacing(2)
        row.addLayout(self.crumbs)
        row.addStretch(1)
        self.use = QPushButton('Use this', checkable=True)
        self.use.setToolTip('The one that `gruve-post-processors run` takes when you name none')
        self.undo = QToolButton(text='Undo', objectName='quiet')
        self.redo = QToolButton(text='Redo', objectName='quiet')
        self.save = QPushButton('Save')
        self.save.setToolTip('Ctrl+S')
        self.help = QToolButton(text='Keys', objectName='quiet')
        for button in self.undo, self.redo, self.use, self.save, self.help:
            row.addWidget(button)
        side = QWidget(objectName='side')
        box = QVBoxLayout(side)
        box.setContentsMargins(8, 8, 4, 8)
        self.new = QToolButton(text='New ▾', popupMode=QToolButton.InstantPopup)
        self.new.setAccessibleName('Make something new')
        menu = QMenu(self.new)
        menu.aboutToShow.connect(lambda: (menu.clear(), self.folder.fill_new(
            menu, self.folder.find_folder(), self.new.mapToGlobal(QPoint(0, self.new.height() + 4)))))
        self.new.setMenu(menu)
        head = QHBoxLayout()
        self.find = QPushButton('Find a node…')
        self.find.setToolTip('Ctrl+P')
        self.find.setStyleSheet(f'text-align: left; color: {look.MUTED}; background: {look.INSET}')
        self.find.clicked.connect(self.find_anything)
        head.addWidget(self.find, 1)
        head.addWidget(self.new)
        box.addLayout(head)
        box.addWidget(self.folder, 1)
        middle = QSplitter(Qt.Vertical)
        middle.addWidget(self.canvas)
        middle.addWidget(self.bench)
        middle.setSizes([670, 220])
        middle.setStretchFactor(0, 1)
        right = QSplitter(Qt.Vertical)
        right.addWidget(self.source)
        right.addWidget(self.about)
        right.setSizes([520, 340])
        right.setStretchFactor(0, 1)
        self.whole = QSplitter()
        for part in side, middle, right:
            self.whole.addWidget(part)
        self.whole.setSizes([222, 898, 420])
        self.whole.setStretchFactor(1, 1)
        for splitter in middle, right, self.whole:
            splitter.setHandleWidth(1)
            splitter.setChildrenCollapsible(False)
        page = QVBoxLayout(self)
        page.setContentsMargins(0, 0, 0, 0)
        page.setSpacing(0)
        page.addWidget(bar)
        page.addWidget(self.whole, 1)

    def _connect(self):
        folder, canvas, source, about, bench = self.folder, self.canvas, self.source, self.about, self.bench
        folder.opened.connect(self.open)
        folder.looked_at.connect(lambda known: about.show_node(self.shelf, known))
        folder.make_wanted.connect(self.ask_new)
        folder.rename_wanted.connect(self.ask_name)
        folder.copy_wanted.connect(self.copy_to_mine)
        folder.delete_wanted.connect(self.delete)
        folder.move_wanted.connect(self.move_file)
        canvas.entered.connect(self.enter)
        canvas.left.connect(self.leave)
        canvas.picked.connect(self._follow_pick)
        canvas.said.connect(self.say)
        canvas.file_wanted.connect(self.open_text)
        source.save_wanted.connect(self.save_now)
        source.row_changed.connect(self._follow_row)
        source.model_wanted.connect(self._choose_model)
        source.definition_wanted.connect(self.open_known)
        source.file_wanted.connect(self.open_text)
        source.looked_at.connect(lambda known: about.show_node(self.shelf, known))
        source.back_wanted.connect(self.show_source)
        about.open_wanted.connect(self.open_known)
        about.file_wanted.connect(self.open)
        about.pretended.connect(self._keep_pretend)
        bench.began.connect(self._begin_run)
        bench.happened.connect(self._follow_run)
        bench.ended.connect(self._end_run)
        bench.real_wanted.connect(self.ask_for_real)
        bench.live.toggled.connect(lambda is_on: is_on and bench.start())
        bench.again.timeout.connect(bench.start)
        bench.words.textChanged.connect(self._run_again)
        self.undo.clicked.connect(lambda: self.canvas.document.undo())
        self.redo.clicked.connect(lambda: self.canvas.document.undo(1))
        self.save.clicked.connect(self.save_now)
        self.use.clicked.connect(self._use_this)
        self.help.clicked.connect(self.show_keys)
        for keys, action in (
            ('Ctrl+S', self.save_now),
            ('Ctrl+Return', self.rehearse),
            ('Ctrl+Enter', self.rehearse),
            ('F1', self.show_keys),
            ('Ctrl+P', self.find_anything),
            ('F6', self._next_part),
        ):
            QShortcut(QKeySequence(keys), self, action)
        QShortcut(QKeySequence('?'), canvas, self.show_keys, context=Qt.WidgetWithChildrenShortcut)

    # Telling ------------------------------------------------------------------------------------

    def say(self, text, is_problem=False):
        tone = look.RED if is_problem else look.MINT
        self.message.setText(text)
        self.message.setStyleSheet(
            f'background: #1b2432; color: {tone}; border: 1px solid #44566f; border-radius: 9px; padding: 9px 14px'
        )
        self.message.adjustSize()
        middle = self.canvas.mapTo(self, QPoint(self.canvas.width() // 2, self.canvas.height()))
        self.message.move(middle.x() - self.message.width() // 2, middle.y() - self.message.height() - 16)
        self.message.show()
        self.message.raise_()
        self.message_end.start(2500 + 45 * len(text))

    def _show_card(self, card, place):
        """Over the whole window. `place` is on the screen."""
        if self.card:
            self.card.close_card()
        self.card, before = card, QApplication.focusWidget()

        def forget():
            if self.card is card:
                self.card = None
                if before and not card.is_left:
                    before.setFocus()

        card.closed.connect(forget)
        card.open_at(self.mapFromGlobal(place))

    # Opening ------------------------------------------------------------------------------------

    def find_document(self, path):
        if path not in self.documents:
            document = self.documents[path] = Document(self.shelf, path, self)
            document.changed.connect(lambda: self._note_change(document))
        return self.documents[path]

    def open(self, path, name=''):
        """Open a file at a node of it. A text opens in the editor, and the canvas stays."""
        try:
            document = self.find_document(path)
        except (OSError, UnicodeError) as problem:
            return self.say(f'{path.name} cannot be opened: {problem}', True)
        if path.suffix not in ENDINGS:
            self.source.show_document(document, is_side=bool(self.levels))
            self.folder.mark(path)
            return None
        name = name or find_main(self.shelf, path) or path.stem
        self.levels = [Level(path, name)]
        self._show_level()
        return None

    def open_text(self, place):
        path = LIBRARY / place.removeprefix('gruve/') if place.startswith('gruve/') else self.shelf.home / place
        if path.is_file():
            self.open(path)
        else:
            self.say(f'There is no file {place}', True)

    def open_known(self, known):
        """Go to where a node is written. What is made of nodes opens on the canvas."""
        if known.face.is_drawn and known.path.suffix in ENDINGS:
            return self.open(known.path, known.face.name)
        self.source.show_document(self.find_document(known.path), is_side=known.path != self.canvas.document.path)
        self.source.go_to(max(0, known.face.row - 1))
        self.about.show_node(self.shelf, known)
        return None

    def _show_level(self, is_new_run=True):
        level = self.levels[-1]
        document = self.find_document(level.path)
        self.canvas.pretend = self.pretend.get(self._find_root(), {})
        self.canvas.open(document, level.name, tuple(item.part for item in self.levels[1:]))
        if is_new_run and len(self.levels) == 1:
            self.canvas.forget_run()
            self.bench.stop()
            self.bench.show_nothing()
            self._run_again()
        self.show_source()
        self._go_to_node(level.name)
        self.folder.mark(level.path, level.name)
        self._show_crumbs()
        self._follow_pick(set())
        self.canvas.setFocus()

    def _go_to_node(self, name):
        face = self.shelf.faces(self.levels[-1].path).get(name)
        if face:
            self.source.go_to(max(0, face.row - 1))

    def show_source(self):
        self.source.show_document(self.canvas.document)

    def enter(self, id):
        """Into a node of nodes, or to the code of any other."""
        part = self.canvas.drawing.part(id)
        level = self.levels[-1]
        known = self.shelf.names(level.path).get(part.calls) if part else None
        if self.canvas.is_outside or not known:
            return
        if not known.face.is_drawn:
            self.open_known(known)
            self.source.editor.setFocus()
            return

        def arrive():
            self.levels.append(Level(known.path, known.face.name, id))
            self._show_level()

        self.canvas.dive(id, arrive)

    def leave(self):
        if len(self.levels) > 1:
            part = self.levels.pop().part
            self._show_level()
            self.canvas.pick({part})

    def _go_out_to(self, depth):
        if depth < len(self.levels):
            part = self.levels[depth].part
            del self.levels[depth:]
            self._show_level()
            self.canvas.pick({part})

    def _show_crumbs(self):
        while self.crumbs.count():
            widget = self.crumbs.takeAt(0).widget()
            widget.hide()
            widget.deleteLater()
        for depth, level in enumerate(self.levels, 1):
            if depth > 1:
                arrow = QLabel('›')
                arrow.setStyleSheet(f'color: {look.FAINT}')
                self.crumbs.addWidget(arrow)
            is_last = depth == len(self.levels)
            text = level.name if depth > 1 else self._find_place(level.path) + (
                f' › {level.name}' if level.name != level.path.stem else '')
            crumb = QPushButton(text, objectName='quiet')
            crumb.setFont(look.sans(15, 600 if is_last else 400))
            crumb.setToolTip(f'{level.path}')
            crumb.clicked.connect(lambda _=False, depth=depth: self._go_out_to(depth))
            self.crumbs.addWidget(crumb)
        self._show_buttons()

    def _find_place(self, path):
        return str(path.relative_to(self.shelf.home)) if path.is_relative_to(self.shelf.home) else (
            f'GRUVE/{path.relative_to(LIBRARY)}')

    def _show_buttons(self):
        document = self.canvas.document
        unsaved = [item for item in self.documents.values() if item.is_changed]
        self.undo.setEnabled(document.can_undo)
        self.redo.setEnabled(document.can_redo)
        self.save.setEnabled(bool(unsaved))
        self.save.setText('Save' if len(unsaved) < 2 else f'Save {len(unsaved)} files')
        root = self.levels[0].path
        is_mine = root.is_relative_to(self.shelf.home)
        self.use.setVisible(is_mine)
        is_used = is_mine and str(root.relative_to(self.shelf.home)) == self.state.get('in_use')
        self.use.setChecked(is_used)
        self.use.setText('In use' if is_used else 'Use this')
        self.setWindowTitle(f'{"• " if unsaved else ""}{self._find_place(root)} – Post-processors')

    def _use_this(self):
        self.state['in_use'] = str(self.levels[0].path.relative_to(self.shelf.home)) if self.use.isChecked() else ''
        self.shelf.remember('state', self.state)
        self.folder.in_use = self.state['in_use']
        self.folder.refresh()
        self._show_buttons()

    # Following ----------------------------------------------------------------------------------

    def _note_change(self, document):
        if self.levels:
            if document is not self.canvas.document:
                self.canvas.refresh()  # The face of a node that stands here may be another one now.
            self._show_buttons()
            self._run_again()
        self.folder.soon.start()

    def _find_part_path(self, id):
        return '/'.join([*(level.part for level in self.levels[1:]), id])

    def _follow_pick(self, ids):
        """Show what was selected at the right: its description, and its line in the code."""
        level = self.levels[-1]
        if self.canvas.drawing is None:
            return
        known = self.shelf.names(level.path)
        part = self.canvas.drawing.part(next(iter(ids))) if len(ids) == 1 else None
        if not part or self.canvas.is_outside:
            state = self.canvas.states.get(self._find_part_path('').rstrip('/')) if self.canvas.states else None
            return self.about.show_node(self.shelf, known.get(level.name), state=state)
        at = self._find_part_path(part.id)
        self.about.show_node(self.shelf, known.get(part.calls), at, self.canvas.states.get(at),
                             self.pretend.get(self._find_root(), {}).get(at), part)
        if not self.source.editor.surface.hasFocus():
            self.show_source()
            self.source.go_to(max(0, part.row - 1), 8)
        return None

    def _follow_row(self, row):
        """The cursor in the code selects the node that is written there."""
        if self.source.document is not self.canvas.document or self.canvas.document.problem or not self.canvas.drawing:
            return
        face = self.shelf.faces(self.canvas.document.path).get(self.canvas.name)
        if self.canvas.is_outside or not face or not face.row <= row <= face.end_row:
            return
        above = [part for part in self.canvas.drawing.parts if part.row <= row and part.id in self.canvas.pieces]
        if above and (part := max(above, key=lambda part: part.row)).row + 3 > row:
            if self.canvas.selection != {part.id}:
                self.canvas.pick({part.id})

    def _choose_model(self, text, put, place):
        card = ModelCard(self, text)
        card.chosen.connect(put)
        self._show_card(card, place)

    # Trying -------------------------------------------------------------------------------------

    def _find_root(self):
        return f'{self.find_document(self.levels[0].path).key}:{self.levels[0].name}' if self.levels else ''

    def _find_command(self):
        if not self.levels:
            return None
        self.source.take()
        root = self.levels[0]
        return {
            'path': root.path,
            'name': root.name,
            'home': self.shelf.home,
            'pretend': self.pretend.get(self._find_root(), {}),
            'drafts': {str(path): text for path, text in self.shelf.drafts.items()},
        }

    def _keep_pretend(self, at, value):
        known = self.pretend.setdefault(self._find_root(), {})
        known.pop(at, None)
        if value:
            known[at] = value
        self.shelf.remember('pretend', {key: value for key, value in self.pretend.items() if value})
        self.canvas.pretend = known
        self.canvas._show_states()
        self._run_again()

    def _run_again(self):
        if self.bench.live.isChecked() and self.levels:
            self.bench.again.start()

    def _begin_run(self, said):
        self.canvas.forget_run(said)
        self.orb.timer.start()
        self.state['said'] = said
        self.shelf.remember('state', self.state)

    def _follow_run(self, event):
        self.canvas.follow(event)

    def _end_run(self, last):
        self.canvas.end_run()
        self.orb.timer.stop()
        self._follow_pick(self.canvas.selection)

    def ask_for_real(self):
        root = self.levels[0]
        effects = find_effects(self.shelf, root.path, root.name)
        card = Card(self, 380)
        card.add_title(f'Run {root.name} for real?')
        for effect in effects or ['Nothing outside of this window happens']:
            line = QLabel(f'•  {effect}', wordWrap=True)
            line.setStyleSheet(f'color: {look.MUTED}')
            card.box.addWidget(line)
        needs_window = any('window in front' in effect for effect in effects)
        go = QPushButton('Run it', objectName='go')
        if needs_window:
            hint = QLabel(
                'It begins after three seconds, so you can click into the window that should get the text.',
                wordWrap=True,
            )
            card.box.addWidget(hint)

        def start():
            card.close_card()
            self._count_down(3) if needs_window else self.bench.start(for_real=True)

        go.clicked.connect(start)
        card.box.addWidget(go)
        self._show_card(card, self.bench.real.mapToGlobal(QPoint(0, -60 - 24 * len(effects) - 60 * needs_window)))
        go.setFocus()

    def _count_down(self, seconds):
        if seconds:
            self.say(f'It begins in {seconds}…')
            QTimer.singleShot(1000, lambda: self._count_down(seconds - 1))
        else:
            self.bench.start(for_real=True)

    # Files --------------------------------------------------------------------------------------

    def save_now(self):
        self.source.settle(self.save_all)

    def rehearse(self):
        self.source.settle(self.bench.start)

    def save_all(self):
        self.source.take()
        for document in self.documents.values():
            if document.is_changed:
                if document.has_moved_on_disk() and not getattr(document, 'is_warned', False):
                    document.is_warned = True
                    self.say(
                        f'Another program changed {document.path.name}. Save again to replace that with what is here',
                        True,
                    )
                    return False
                try:
                    document.save()
                    document.is_warned = False
                except (OSError, CannotDo) as problem:
                    self.say(f'{document.path.name} could not be saved: {problem}', True)
                    return False
        self._show_buttons()
        self.folder.refresh()
        return True

    def _reopen(self, moved=lambda path: path):
        """After files moved: read what is open again, from where it is now."""
        levels = [level._replace(path=moved(level.path)) for level in self.levels]
        for document in self.documents.values():
            document.changed.disconnect()
        self.documents = {}
        self.source.document = None
        self.canvas.document = None
        self.folder.refresh()
        while levels and not levels[-1].path.is_file():
            levels.pop()
        self.levels = levels
        if levels:
            self._show_level()
        else:
            self.open_something()

    def open_something(self):
        """What is in use, or the first file that has nodes."""
        used = self.shelf.home / self.state.get('in_use', '')
        files = [used] if used.is_file() else [path for path in self.shelf.files() if self.shelf.faces(path)]
        self.open(files[0] if files else LIBRARY / 'examples/never_lose_words.py')

    def _is_settled(self):
        """Files only move when nothing is open that would be written to their old place."""
        self.source.take()
        if any(document.is_changed for document in self.documents.values()):
            self.say('Save your changes first', True)
            return False
        return True

    def ask_new(self, kind, folder, place):
        what = {'nodes': ('New post-processor', '.py'), 'folder': ('New folder', '')}.get(
            kind, (f'New {kind} file', kind)
        )
        card = NameCard(self, what[0], '', f'In {folder.name}', 'Make')
        card.chosen.connect(lambda name: self.make(kind, folder / (name if name.endswith(what[1]) else name + what[1])))
        self._show_card(card, place)

    def make(self, kind, path):
        try:
            if kind == 'folder':
                path = self.shelf.inside(path)
                if not path.name.isidentifier():
                    raise CannotDo(f'`{path.name}` cannot be imported. Use letters, digits and _')
                path.mkdir(parents=True)
            else:
                path = self.shelf.make(path, is_code=kind == '.py')
        except (CannotDo, OSError) as problem:
            return self.say(str(problem), True)
        self.folder.refresh()
        if path.is_file():
            self.open(path)
        return None

    def ask_name(self, path, place):
        card = NameCard(self, f'Rename {path.name}', path.name, 'Every line that imports it is changed with it.')
        card.chosen.connect(
            lambda name: self.move_file(
                path, path.with_name(name if path.is_dir() or '.' in name else name + path.suffix)
            )
        )
        self._show_card(card, place)

    def move_file(self, old, new):
        if not self._is_settled():
            return
        try:
            changed = self.shelf.move(old, new)
        except (CannotDo, OSError) as problem:
            return self.say(str(problem), True)
        before, after = str(old.relative_to(self.shelf.home)), str(new.relative_to(self.shelf.home))
        used = self.state.get('in_use', '')
        if used == before or used.startswith(f'{before}/'):
            self.state['in_use'] = self.folder.in_use = after + used.removeprefix(before)
            self.shelf.remember('state', self.state)
        self.pretend = self.shelf.recall('pretend')
        self._reopen(lambda path: new / path.relative_to(old) if path.is_relative_to(old) else path)
        self.say(
            f'Moved to {after}'
            + (f'. {len(changed)} file{"s" * (len(changed) > 1)} that use it now say so' if changed else '')
        )
        return None

    def delete(self, path):
        if not self._is_settled():
            return
        users = [] if path.is_dir() else self.shelf.users(path)
        try:
            trashed = self.shelf.delete(path)
        except OSError as problem:
            return self.say(str(problem), True)
        self._reopen()
        note = f'. {users[0].name} still uses it' if users else ''
        self.say(f'{path.name} is in the trash{note}', bool(users))
        card = Card(self, 330)
        card.add_title(f'{path.name} is in the trash')
        back = QPushButton('Put it back')

        def restore():
            card.close_card()
            try:
                self.shelf.restore(trashed)
            except (CannotDo, OSError) as problem:
                return self.say(str(problem), True)
            self._reopen()
            return None

        back.clicked.connect(restore)
        card.box.addWidget(back)
        self.message.hide() if not users else None
        self._show_card(card, self.folder.mapToGlobal(QPoint(8, self.folder.height() - 110)))
        return None

    def copy_to_mine(self, path):
        """A copy that can be changed. Texts of the library that it names keep working from there."""
        target, number = self.shelf.home / path.name, 1
        while target.exists():
            number += 1
            target = self.shelf.home / f'{path.stem}_{number}{path.suffix}'
        self.shelf.write(target, path.read_bytes().decode('utf-8'))
        self.folder.refresh()
        self.open(target)
        self.say(f'{target.name} is yours now')

    # The rest -----------------------------------------------------------------------------------

    def find_anything(self):
        examples = [known for path in sorted((LIBRARY / 'examples').iterdir()) if path.suffix in ENDINGS
                    for known in self.shelf._known(path).values()]
        card = AddCard(self, [*self.shelf.all_nodes(), *examples], 'Opens where it is written')
        card.search.setPlaceholderText('Open a node…')
        card.chosen.connect(self.open_known)
        card.wanted.connect(
            lambda name, is_code: self.make('.py' if is_code else 'nodes', self.shelf.home / f'{name}.py')
        )
        self._show_card(card, self.canvas.mapToGlobal(QPoint(self.canvas.width() // 2 - 180, 40)))

    def show_keys(self):
        card = Card(self, 620)
        rows = []
        for title, keys in KEYS:
            rows.append(f'<tr><td colspan="2" style="padding-top:8px"><b>{title}</b></td></tr>')
            rows += [
                f'<tr><td style="color:{look.SKY}; padding-right:18px">{key}</td>'
                f'<td style="color:{look.MUTED}">{what}</td></tr>'
                for key, what in keys
            ]
        page = QLabel(f'<table cellpadding="2">{"".join(rows)}</table>')
        page.setTextFormat(Qt.RichText)
        card.box.addWidget(page)
        self._show_card(card, self.canvas.mapToGlobal(QPoint((self.canvas.width() - 620) // 2, 30)))

    def _next_part(self):
        parts = [self.folder, self.canvas, self.bench.words, self.source.editor]
        now = next(
            (place for place, part in enumerate(parts) if part.hasFocus() or part.isAncestorOf(self.focusWidget())), 0
        )
        parts[(now + 1) % len(parts)].setFocus()

    def mousePressEvent(self, event):
        if self.card:
            self.card.close_card()

    def changeEvent(self, event):
        """Coming back from another program: take over what it changed in files that are not changed here."""
        if event.type() == QEvent.ActivationChange and self.isActiveWindow() and self.levels:
            for document in self.documents.values():
                if (
                    not document.is_library
                    and not document.is_changed
                    and document.path.is_file()
                    and document.has_moved_on_disk()
                ):
                    document.reload()
        super().changeEvent(event)

    def closeEvent(self, event):
        self.source.take()
        unsaved = [document.path.name for document in self.documents.values() if document.is_changed]
        if unsaved and not getattr(self, 'may_close', False):
            event.ignore()
            card = Card(self, 360)
            card.add_title('Save your changes?', ', '.join(unsaved))
            row = QHBoxLayout()

            def leave(is_saving):
                card.close_card()
                if not is_saving or self.save_all():
                    self.may_close = True
                    self.close()

            for text, is_saving, name in ('Save', True, 'go'), ('Throw away', False, ''):
                button = QPushButton(text, objectName=name)
                button.clicked.connect(lambda _=False, is_saving=is_saving: leave(is_saving))
                row.addWidget(button)
            card.box.addLayout(row)
            self._show_card(card, self.mapToGlobal(QPoint(self.width() // 2 - 180, 90)))
            return
        self.bench.stop()
        self.folder.soon.stop()
        self.source.typing.stop()
        self.services.dispose()
        event.accept()
