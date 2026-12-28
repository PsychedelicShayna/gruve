"""The window: your folder at the left, a graph and its source next to each other, and below them a place to run it.

It holds the files that are open and passes on what happens in one part to the others. The graph and the
source show one document, so there is nothing to bring in step.
"""
from pathlib import Path
from typing import NamedTuple

from PySide6.QtCore import QEvent, QPoint, QPointF, QSize, Qt, QTimer
from PySide6.QtGui import QKeySequence, QPainter, QShortcut
from PySide6.QtWidgets import (QApplication, QButtonGroup, QHBoxLayout, QLabel, QMenu, QPushButton, QSplitter,
                               QStackedWidget, QToolButton, QVBoxLayout, QWidget)

from ...shape.nodes.dictation import Dictation
from ...shape.nodes.shelf import LIBRARY, CannotDo
from ..editor import EditorServices
from . import look
from .bench import Bench
from .canvas import Canvas
from .cards import AddCard, Card, DictationCard, ModelCard, NameCard, shorten_home
from .document import Document
from .folder import Folder, find_main
from .pieces import ENDED
from .source import Source
from .start import Start

KEYS = (
    (
        'Add',
        (
            ('A', 'Add a node: after the selected one, into the selected wire, or before the end'),
            ('Right-click', 'Everything that can be done with what is there'),
            ('Drag from a ring', 'Draw a wire. Let go anywhere to add a node there'),
            ('W', 'Lead a wire from the selected node, without the mouse'),
            ('Ctrl+G', 'Make one node of the selected ones'),
            ('Ctrl+D', 'Duplicate'),
        ),
    ),
    (
        'Go',
        (
            ('Click a node', 'Show its code'),
            ('Enter  or  double-click', 'Go inside a graph, or write in the code'),
            ('Arrow keys', 'Select the next node that way'),
            ('Esc', 'Go out again'),
            ('F,  T', 'Show everything, arrange everything'),
            ('Ctrl+P', 'Open any node by name'),
            ('Ctrl+1, 2, 3', 'Graph, both, or source'),
            ('F6', 'Next part of the window'),
        ),
    ),
    (
        'Change',
        (
            ('Click a value  or  V', 'Change it'),
            ('Click a gold word  or  M', 'Choose what happens where wires meet'),
            ('Drag a wire off its ring', 'Put it somewhere else, or let it go'),
            ('F2', 'Name what comes out of a node'),
            ('Del', 'Remove'),
            ('F12 in the code', 'Open what is at the cursor, or choose its model'),
            ('Ctrl+Z,  Ctrl+Shift+Z', 'Undo and redo, for the graph and the source'),
        ),
    ),
    (
        'Use',
        (
            ('Ctrl+Enter', 'Run it on what you say. What would leave waits for your click'),
            ('Ctrl+S', 'Save'),
        ),
    ),
)
VIEWS = ('graph', 'Graph'), ('both', 'Both'), ('source', 'Source')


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


class Window(QWidget):
    def __init__(self, shelf, dictation=None):
        super().__init__(objectName='window')
        self.shelf, self.dictation = shelf, dictation or Dictation()
        self.documents, self.levels = {}, []
        self.setWindowTitle('Post-processors')
        self.setStyleSheet(look.STYLE)
        room = self.screen().availableGeometry()
        self.resize(min(1840, max(1100, room.width() * 15 // 16)), min(1100, max(700, room.height() * 15 // 16)))
        self.services = EditorServices(libraries={'gruve': LIBRARY, 'mine': shelf.home}, parent=self)
        self.folder, self.canvas, self.bench = Folder(shelf), Canvas(), Bench()
        self.source, self.start = Source(self.services), Start(shelf)
        self.bench.command = self._find_command
        self.card = None
        self.state = shelf.recall('state')
        self.view = self.state.get('view', 'both')
        self._lay_out()
        self._connect()
        self.message = QLabel(self)
        self.message.hide()
        self.message_end = QTimer(self, singleShot=True)
        self.message_end.timeout.connect(self.message.hide)
        self.bench.words.setPlainText(self.state.get('said', ''))
        self.bench.asks.setChecked(self.state.get('asks', False))
        self.source.vim.setChecked(self.state.get('vim', True))
        self._look_at_dictation()
        self._show_parts()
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
        self.views = QWidget()
        switch = QHBoxLayout(self.views)
        switch.setContentsMargins(0, 0, 0, 0)
        switch.setSpacing(0)
        group = QButtonGroup(self)
        self.view_buttons = {}
        for place, (name, text) in enumerate(VIEWS):
            corners = 'border-radius: 0' if place == 1 else (
                f'border-top-{"right" if not place else "left"}-radius: 0; '
                f'border-bottom-{"right" if not place else "left"}-radius: 0')
            button = QPushButton(text, checkable=True)
            button.setStyleSheet(f'QPushButton {{ {corners}; {"border-left: 0" if place else ""} }}')
            button.clicked.connect(lambda _=False, name=name: self.set_view(name))
            group.addButton(button)
            switch.addWidget(button)
            self.view_buttons[name] = button
        row.addWidget(self.views)
        row.addSpacing(16)
        self.undo = QToolButton(text='Undo', objectName='quiet')
        self.redo = QToolButton(text='Redo', objectName='quiet')
        self.save = QPushButton('Save')
        self.save.setToolTip('Ctrl+S')
        self.use = QPushButton('Use in dictation…')
        self.help = QToolButton(text='Keys', objectName='quiet')
        for button in self.undo, self.redo, self.save, self.use, self.help:
            row.addWidget(button)
        side = QWidget(objectName='side')
        box = QVBoxLayout(side)
        box.setContentsMargins(8, 8, 4, 8)
        box.setSpacing(2)
        head = QHBoxLayout()
        title = QLabel('Your folder')
        title.setFont(look.sans(14, 600))
        self.new = QToolButton(text='New ▾', popupMode=QToolButton.InstantPopup)
        self.new.setAccessibleName('Make something new')
        menu = QMenu(self.new)
        menu.aboutToShow.connect(lambda: (menu.clear(), self.folder.fill_new(
            menu, self.folder.find_folder(self.folder.currentItem()), self._find_below(self.new))))
        self.new.setMenu(menu)
        head.addWidget(title, 1)
        head.addWidget(self.new)
        box.addLayout(head)
        self.place = QLabel()
        self.place.setStyleSheet(f'color: {look.FAINT}; font-size: 12px; padding-bottom: 6px')
        self.place.setToolTip(str(self.shelf.home))
        self.place.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.place.setText(self.place.fontMetrics().elidedText(shorten_home(self.shelf.home), Qt.ElideMiddle, 210))
        box.addWidget(self.place)
        box.addWidget(self.folder, 1)
        self.pair = QSplitter()
        self.pair.addWidget(self.canvas)
        self.pair.addWidget(self.source)
        self.pair.setSizes([780, 560])
        self.work = QSplitter(Qt.Vertical)
        self.work.addWidget(self.pair)
        self.work.addWidget(self.bench)
        self.work.setSizes([670, 230])
        self.work.setStretchFactor(0, 1)
        self.pages = QStackedWidget()
        self.pages.addWidget(self.start)
        self.pages.addWidget(self.work)
        whole = QSplitter()
        whole.addWidget(side)
        whole.addWidget(self.pages)
        whole.setSizes([232, 1300])
        whole.setStretchFactor(1, 1)
        for splitter in self.pair, self.work, whole:
            splitter.setHandleWidth(1)
            splitter.setChildrenCollapsible(False)
        page = QVBoxLayout(self)
        page.setContentsMargins(0, 0, 0, 0)
        page.setSpacing(0)
        page.addWidget(bar)
        page.addWidget(whole, 1)

    def _connect(self):
        folder, canvas, source, bench = self.folder, self.canvas, self.source, self.bench
        folder.opened.connect(self.open)
        folder.make_wanted.connect(self.ask_new)
        folder.rename_wanted.connect(self.ask_name)
        folder.copy_wanted.connect(self.copy_to_mine)
        folder.delete_wanted.connect(self.delete)
        folder.move_wanted.connect(self.move_file)
        folder.use_wanted.connect(lambda path: (self.open(path), self.ask_dictation()))
        self.start.make_wanted.connect(
            lambda kind, button: self.ask_new(kind, self.shelf.home, self._find_below(button)))
        self.start.copy_wanted.connect(self.copy_to_mine)
        canvas.entered.connect(self.enter)
        canvas.left.connect(self.leave)
        canvas.picked.connect(self._follow_pick)
        canvas.said.connect(self.say)
        canvas.file_wanted.connect(self.open_text)
        canvas.made.connect(self.write_node)
        canvas.copy_wanted.connect(lambda: self.copy_to_mine(self.levels[0].path))
        source.save_wanted.connect(self.save_now)
        source.row_changed.connect(self._follow_row)
        source.model_wanted.connect(self._choose_model)
        source.definition_wanted.connect(self.open_known)
        source.file_wanted.connect(self.open_text)
        source.back_wanted.connect(lambda: self.canvas.pick(set()) if self.has_graph else self.show_source())
        source.copy_wanted.connect(lambda: self.copy_to_mine(self.source.path))
        source.vim_wanted.connect(self._set_vim)
        bench.began.connect(self._begin_run)
        bench.happened.connect(self.canvas.follow)
        bench.ended.connect(self._end_run)
        bench.done.connect(self.canvas.mark_done)
        bench.asks.toggled.connect(lambda asks: self._remember(asks=asks))
        self.undo.clicked.connect(lambda: self._find_active().undo())
        self.redo.clicked.connect(lambda: self._find_active().undo(1))
        self.save.clicked.connect(self.save_now)
        self.use.clicked.connect(self.ask_dictation)
        self.help.clicked.connect(self.show_keys)
        for keys, action in (
            ('Ctrl+S', self.save_now),
            ('Ctrl+Return', self.run),
            ('Ctrl+Enter', self.run),
            ('F1', self.show_keys),
            ('Ctrl+P', self.find_anything),
            ('F6', self._next_part),
            *((f'Ctrl+{number}', lambda name=name: self.set_view(name)) for number, (name, _) in enumerate(VIEWS, 1)),
        ):
            QShortcut(QKeySequence(keys), self, action)
        QShortcut(QKeySequence('?'), canvas, self.show_keys, context=Qt.WidgetWithChildrenShortcut)

    @staticmethod
    def _find_below(widget):
        return widget.mapToGlobal(QPoint(0, widget.height() + 4))

    # Telling ------------------------------------------------------------------------------------

    def say(self, text, is_problem=False):
        tone = look.RED if is_problem else look.MINT
        self.message.setText(text)
        self.message.setStyleSheet(
            f'background: #1b2432; color: {tone}; border: 1px solid #44566f; border-radius: 9px; padding: 9px 14px'
        )
        self.message.adjustSize()
        over = self.pair if self.levels or self.source.document else self.pages
        middle = over.mapTo(self, QPoint(over.width() // 2, over.height()))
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

    def _remember(self, **facts):
        """Keep something about how the window is used, for the next time."""
        self.state |= facts
        self.shelf.remember('state', self.state)

    # What is in view ----------------------------------------------------------------------------

    @property
    def has_graph(self):
        """Whether what is open is made of nodes. While its code cannot be read, it stays what it was."""
        return bool(self.levels) and self.canvas.document is not None and (
            self.canvas.document.path, self.canvas.name) == self.levels[-1][:2]

    def set_view(self, name):
        self.view = name
        self._remember(view=name)
        self._show_parts()
        (self.source.editor if name == 'source' or not self.has_graph else self.canvas).setFocus()

    def _show_parts(self):
        """Only what there is something to show in. A file without a graph has its source alone."""
        is_open = bool(self.levels or self.source.document)
        self.pages.setCurrentWidget(self.work if is_open else self.start)
        view = self.view if self.has_graph else 'source'
        self.canvas.setVisible(view != 'source')
        self.source.setVisible(view != 'graph')
        self.bench.setVisible(bool(self.levels))
        self.views.setVisible(is_open)
        for name, button in self.view_buttons.items():
            button.setChecked(name == view)
            button.setEnabled(self.has_graph or name == 'source')
            button.setToolTip('' if self.has_graph else 'This file has no graph')
        for button in self.undo, self.redo, self.save:
            button.setVisible(is_open)
        self._show_crumbs()

    def _show_crumbs(self):
        while self.crumbs.count():
            widget = self.crumbs.takeAt(0).widget()
            widget.hide()
            widget.deleteLater()

        def add(text, tip, is_last, action=None):
            if self.crumbs.count():
                arrow = QLabel('›')
                arrow.setStyleSheet(f'color: {look.FAINT}')
                self.crumbs.addWidget(arrow)
            crumb = QPushButton(text, objectName='quiet')
            crumb.setFont(look.sans(15, 600 if is_last else 400))
            crumb.setToolTip(tip)
            if action:
                crumb.clicked.connect(lambda: action(crumb))
            self.crumbs.addWidget(crumb)

        document = self.find_document(self.levels[0].path) if self.levels else self.source.document
        if not document:
            add('Post-processors', '', True)
        else:
            root = document.path
            names = list(self.shelf.faces(root))
            is_alone = len(self.levels) < 2
            add(self._find_place(root), str(root), is_alone and len(names) < 2, lambda _: self._go_out_to(1))
            if self.levels and (len(names) > 1 or names and names[0] != self.levels[0].name):
                add(f'{self.levels[0].name} ▾', 'What else is in this file', is_alone, self._choose_in_file)
            for depth, level in enumerate(self.levels[1:], 2):
                add(level.name, str(level.path), depth == len(self.levels),
                    lambda _, depth=depth: self._go_out_to(depth))
        self._show_buttons()

    def _choose_in_file(self, crumb):
        """The other nodes in this file."""
        menu, path = QMenu(self), self.levels[0].path
        for name, face in self.shelf.faces(path).items():
            action = menu.addAction(f'{name}\t{"graph" if face.is_drawn else "Python"}',
                                    lambda name=name: self.open(path, name))
            action.setEnabled(name != self.levels[-1].name)
        menu.popup(self._find_below(crumb))

    def _find_place(self, path):
        return str(path.relative_to(self.shelf.home)) if path.is_relative_to(self.shelf.home) else (
            f'gruve/{path.relative_to(LIBRARY)}')

    def _find_active(self):
        """The document that undo is about: that in the source while someone writes there, or else the graph."""
        focus = QApplication.focusWidget()
        is_writing = focus is not None and self.source.isAncestorOf(focus)
        return self.source.document if self.source.document and (is_writing or not self.has_graph) else (
            self.canvas.document)

    def _show_buttons(self):
        document = self._find_active()
        unsaved = [item for item in self.documents.values() if item.is_changed]
        self.undo.setEnabled(bool(document) and document.can_undo)
        self.redo.setEnabled(bool(document) and document.can_redo)
        self.save.setEnabled(bool(unsaved))
        self.save.setText('Save' if len(unsaved) < 2 else f'Save {len(unsaved)} files')
        target = self._find_target()
        self.use.setVisible(bool(target))
        is_used = bool(target) and self.menu_names.get(target) == self.menu_used != ''
        self.use.setText('In use in dictation' if is_used else 'Use in dictation…')
        self.use.setStyleSheet(f'color: {look.MINT}; border-color: #4b9682' if is_used else '')
        root = self.levels[0].path if self.levels else document and document.path
        self.setWindowTitle(
            f'{"• " if unsaved else ""}{self._find_place(root)} – Post-processors' if root else 'Post-processors')

    # Opening ------------------------------------------------------------------------------------

    def find_document(self, path):
        if path not in self.documents:
            document = self.documents[path] = Document(self.shelf, path, self)
            document.changed.connect(lambda: self._note_change(document))
        return self.documents[path]

    def open(self, path, name=''):
        """Open a file at a node of it. A file without nodes opens in the source, and the graph stays."""
        try:
            document = self.find_document(path)
        except (OSError, UnicodeError) as problem:
            return self.say(f'{path.name} cannot be opened: {problem}', True)
        if name := name or (find_main(self.shelf, path) if path.suffix == '.py' and path.parent != LIBRARY else ''):
            is_new, self.levels = self.levels != [Level(path, name)], [Level(path, name)]
            self._show_level(is_new)
            if path.is_relative_to(self.shelf.home):
                self._remember(open=str(path.relative_to(self.shelf.home)))
        else:
            self._show_side(document)
            self.folder.mark(path)
        return None

    def _show_side(self, document, face=None):
        """Something in the source that is not what is open, such as a text that a node uses."""
        if self.levels and not self.has_graph and (document.path, face and face.name) == self.levels[-1][:2]:
            self.show_source()  # It is what is open.
        else:
            back = 'the graph' if self.has_graph else self.levels[-1].path.name if self.levels else ''
            self.source.show_document(document, face.name if face else '', face, back)
        if self.has_graph and self.view == 'graph':
            self.set_view('both')
        self._show_parts()

    def open_text(self, place):
        path = LIBRARY / place.removeprefix('gruve/') if place.startswith('gruve/') else self.shelf.home / place
        if path.is_file():
            self.open(path)
        else:
            self.say(f'There is no file {place}', True)

    def open_known(self, known):
        """Go to where a node is written. What is made of nodes opens as a graph."""
        if known.face.is_drawn:
            return self.open(known.path, known.face.name)
        self._show_side(self.find_document(known.path), known.face)
        self.source.editor.setFocus()
        return None

    def write_node(self, known):
        """A node is new. Show its code, with the cursor where what it does begins."""
        self._show_side(self.find_document(known.path), known.face)
        if not known.face.is_drawn:
            self.source.go_to(known.face.end_row - 1, 4)
            self.source.editor.setFocus()

    def _show_level(self, is_new=False):
        """What the last run gave stays on a graph until another one is opened."""
        level = self.levels[-1]
        document = self.find_document(level.path)
        if document.draw(level.name):
            self.canvas.open(document, level.name, tuple(item.part for item in self.levels[1:]))
        if is_new:
            self.canvas.forget_run()
            self.bench.stop()
            self.bench.show_nothing()
        self.show_source()
        self.folder.mark(level.path)
        self._show_parts()
        (self.canvas if self.canvas.isVisible() else self.source.editor).setFocus()

    def show_source(self):
        """The code of what is open."""
        if self.levels:
            level = self.levels[-1]
            face = self.shelf.faces(level.path).get(level.name)
            is_alone = level.name == level.path.stem
            self.source.show_document(self.find_document(level.path), '' if is_alone else level.name, face)

    def enter(self, id):
        """Into a node of nodes, or into the code of any other."""
        part = self.canvas.drawing.part(id)
        known = self.shelf.names(self.levels[-1].path).get(part.calls) if part else None
        if not known:
            return
        if not known.face.is_drawn:
            self._show_side(self.find_document(known.path), known.face)
            self.source.editor.setFocus()
            return

        def arrive():
            self.levels.append(Level(known.path, known.face.name, id))
            self._show_level()

        self.canvas.dive(id, arrive)

    def leave(self):
        if len(self.levels) > 1:
            self._go_out_to(len(self.levels) - 1)

    def _go_out_to(self, depth):
        if depth < len(self.levels):
            part = self.levels[depth].part
            del self.levels[depth:]
            self._show_level()
            self.canvas.pick({part})

    # Following ----------------------------------------------------------------------------------

    def _note_change(self, document):
        if self.levels and not document.problem:
            level = self.levels[-1]
            if document.path == level.path:
                face = self.shelf.faces(level.path).get(level.name)
                name = level.name if face or len(self.levels) > 1 else find_main(self.shelf, level.path)
                is_drawn = bool(name and document.draw(name))
                if name and (name, is_drawn) != (level.name, self.has_graph):
                    # Someone gave it another name in the source, or made a graph of a function, or the reverse.
                    self.levels[-1] = level._replace(name=name)
                    if is_drawn:
                        self.canvas.open(document, name, tuple(item.part for item in self.levels[1:]))
                    else:
                        self.canvas.name = ''
                    self._show_parts()
            elif self.has_graph:
                self.canvas.refresh()  # The face of a node that stands here may be another one now.
            if self.source.document is document and self.source.name not in ('', *self.shelf.faces(document.path)):
                # The node in the source is gone, such as after an undo. The canvas has to follow first.
                QTimer.singleShot(0, lambda: self._follow_pick(self.canvas.selection))
        self._show_buttons()
        self.folder.soon.start()

    def _find_known(self, ids):
        """The part that is selected, and the node that it calls."""
        part = self.canvas.drawing.part(next(iter(ids))) if len(ids) == 1 and self.canvas.drawing else None
        return part, part and self.shelf.names(self.levels[-1].path).get(part.calls)

    def _follow_pick(self, ids):
        """Show the code of what was selected, and below what it did in the last run."""
        if not self.has_graph:
            return
        part, known = self._find_known(ids)
        self._show_detail(part)
        focus = QApplication.focusWidget()
        if self.view == 'graph' or focus and self.source.isAncestorOf(focus):
            return
        if known:
            self.source.show_document(self.find_document(known.path), known.face.name, known.face, 'the graph')
        else:
            self.show_source()

    def _show_detail(self, part):
        """The whole text that a node gave, which has no room on the canvas."""
        at = '/'.join([*(level.part for level in self.levels[1:]), part.id]) if part else ''
        state = self.canvas.states.get(at)
        if not part or not state or not state.count and not state.phase:
            return self.bench.show_detail(None)
        name = part.id if part.is_named else part.calls
        what = 'gave' if state.count else 'failed' if state.phase == 'failed' else ENDED.get(state.phase, '')
        scores = {key: value for key, value in state.facts.items() if isinstance(value, float) and 0 <= value <= 1}
        return self.bench.show_detail((f'{name} {what}', state.text if state.count or state.act else '', scores))

    def _follow_row(self, row):
        """The cursor in the source selects the node that is written there."""
        canvas = self.canvas
        if not self.has_graph or self.source.document is not canvas.document or canvas.document.problem:
            return
        face = self.shelf.faces(canvas.document.path).get(canvas.name)
        if not face or not face.row <= row <= face.end_row:
            return
        above = [part for part in canvas.drawing.parts if part.row <= row and part.id in canvas.pieces]
        if above and (part := max(above, key=lambda part: part.row)).row + 3 > row:
            if canvas.selection != {part.id}:
                canvas.pick({part.id})

    def _choose_model(self, text, put, place):
        card = ModelCard(self, text)
        card.chosen.connect(put)
        self._show_card(card, place)

    def _set_vim(self, on):
        if self.source.editor.set_vim(on):
            self._remember(vim=on)
        else:
            self.say(self.source.editor.vim_problem, True)

    # Running ------------------------------------------------------------------------------------

    def _find_command(self):
        if not self.levels:
            return None
        self.source.take()
        root = self.levels[0]
        return {
            'path': root.path,
            'name': root.name,
            'home': self.shelf.home,
            'drafts': {str(path): text for path, text in self.shelf.drafts.items()},
        }

    def run(self):
        self.source.settle(self.bench.start)

    def _begin_run(self, said):
        self.canvas.forget_run(said)
        self.orb.timer.start()
        self._remember(said=said)

    def _end_run(self, last):
        self.canvas.end_run()
        self.orb.timer.stop()
        if self.has_graph:
            self._show_detail(self._find_known(self.canvas.selection)[0])

    # Dictation ----------------------------------------------------------------------------------

    def _find_target(self):
        """What is open, as dictation knows it, or '' if it is not one of the person's own."""
        if not self.levels or not self.levels[0].path.is_relative_to(self.shelf.home):
            return ''
        return f'{self.levels[0].path}:{self.levels[0].name}'

    def _look_at_dictation(self):
        entries = self.dictation.entries()
        self.menu_names = {target: name for name, target in entries.items()}
        self.menu_used = self.dictation.used if self.dictation.is_there else ''
        used = entries.get(self.menu_used, '').rpartition(':')[0]
        self.folder.used = Path(used) if used else None
        self.folder.refresh()

    def ask_dictation(self):
        self._look_at_dictation()
        target = self._find_target()
        if not target:
            return
        card = DictationCard(self, self.dictation, target, self.menu_names.get(target, ''), self.menu_used,
                             self._find_before(), any(document.is_changed for document in self.documents.values()))
        card.wanted.connect(lambda what: self.source.settle(lambda: self._set_dictation(target, what)))
        self._show_card(card, self._find_below(self.use) - QPoint(card.width() - self.use.width(), 0))

    def _find_before(self):
        """What GRUVE used before anything from here, to go back to."""
        before = self.state.get('before', '')
        return '' if before in self.menu_names.values() else before

    def _set_dictation(self, target, what):
        """`what` is 'use', 'add', 'stop' or 'remove'."""
        if what in ('use', 'add') and not self.save_all():
            return
        before, was_used = self._find_before(), self.menu_used
        try:
            if what in ('use', 'add'):
                name = self.dictation.add(target, self.shelf.home)
                if what == 'use':
                    if was_used not in self.menu_names.values():
                        self._remember(before=was_used)
                    self.dictation.use(name)
                    self.say('GRUVE uses it from your next dictation on')
                else:
                    self.say(f'It is in the menu of GRUVE now, as {name}')
            elif what == 'stop':
                self.dictation.use(before)
                self.say(self._say_used(before))
            else:
                self.dictation.remove(target, before)
                self.say(f'It is out of the menu. {self._say_used(before) if was_used != self.dictation.used else ""}')
        except (OSError, ValueError) as problem:
            self.say(f'That did not work: {problem}', True)
        self._look_at_dictation()
        self._show_buttons()

    def _say_used(self, wanted):
        if self.dictation.used:
            return f'GRUVE uses {self.dictation.used} again'
        return 'GRUVE uses your words as you say them' + (
            f'. Choose {wanted} in its own menu to have that again' if wanted else '')

    # Files --------------------------------------------------------------------------------------

    def save_now(self):
        self.source.settle(self.save_all)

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
        self.documents, self.levels = {}, []
        self.source.document = self.canvas.document = None
        self._look_at_dictation()
        while levels and not levels[-1].path.is_file():
            levels.pop()
        self.levels = levels
        if levels:
            self._show_level(is_new=True)  # What waits for a click may be about a file that has moved.
        else:
            self.open_something()

    def open_something(self):
        """What was open the last time, or the first file that has nodes. In an empty folder, how to begin."""
        last = self.shelf.home / self.state.get('open', '')
        files = [last] if last.is_file() else [path for path in self.shelf.files()
                                               if path.suffix == '.py' and self.shelf.faces(path)]
        self.open(files[0]) if files else self._show_parts()

    def _is_settled(self):
        """Files only move when nothing is open that would be written to their old place."""
        self.source.take()
        if any(document.is_changed for document in self.documents.values()):
            self.say('Save your changes first', True)
            return False
        return True

    def ask_new(self, kind, folder, place):
        title, ending = {'graph': ('What is the graph for?', '.py'), '.py': ('What does the function do?', '.py'),
                         '.md': ('Name of the text', '.md'), 'folder': ('Name of the folder', '')}[kind]
        place_in = '' if folder == self.shelf.home else f'{folder.relative_to(self.shelf.home)}/'
        note = {'graph': f'A name such as field_notes. It becomes the file {place_in}field_notes.py',
                '.py': f'A name such as as_list. It becomes the file {place_in}as_list.py'}.get(kind, '')
        card = NameCard(self, title, '', note, 'Make')
        card.chosen.connect(lambda name: self.make(kind, folder / (name if name.endswith(ending) else name + ending)))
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
            if kind == '.py':
                self.write_node(self.shelf._known(path)[path.stem])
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
        after = new.relative_to(self.shelf.home)
        try:
            self.dictation.follow(old, new, self.shelf.home)
            problem = ''
        except (OSError, ValueError) as error:
            problem = f'GRUVE still looks for {old.name} when you dictate: {error}'
        self._reopen(lambda path: new / path.relative_to(old) if path.is_relative_to(old) else path)
        if problem:
            return self.say(problem, True)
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
        notes = [f'{users[0].name} still uses it.'] if users else []
        for name, target in self.dictation.entries().items():
            if Path(target.rpartition(':')[0]).is_relative_to(path):
                was_used = name == self.dictation.used
                try:
                    self.dictation.remove(target, self._find_before())
                except (OSError, ValueError) as problem:
                    notes.append(f'{name} is still in the menu of GRUVE: {problem}.')
                else:
                    notes += [f'{self._say_used(self._find_before())}.'] * was_used
        self._reopen()
        card = Card(self, 330)
        card.add_title(f'{path.name} is in the trash', ' '.join(notes))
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
        self._show_card(card, self.folder.mapToGlobal(QPoint(8, self.folder.height() - 110)))
        return None

    def copy_to_mine(self, path):
        """A copy of an example or of a file of one's own. Texts of the library that it names stay where they are."""
        is_mine = path.is_relative_to(self.shelf.home)
        target, number = (path if is_mine else self.shelf.home / path.name), 1
        while target.exists():
            number += 1
            target = target.with_name(f'{path.stem}_{number}{path.suffix}')
        self.shelf.write(target, self.shelf.text(path))
        self.folder.refresh()
        self.open(target)
        self.say(f'{target.name} is in your folder')

    # The rest -----------------------------------------------------------------------------------

    def find_anything(self):
        card = AddCard(self, self.shelf.all_nodes(), 'Opens where it is written')
        card.search.setPlaceholderText('Open a node…')
        card.chosen.connect(self.open_known)
        card.wanted.connect(
            lambda name, is_code: self.make('.py' if is_code else 'graph', self.shelf.home / f'{name}.py')
        )
        self._show_card(card, self.pages.mapToGlobal(QPoint(self.pages.width() // 2 - 180, 40)))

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
        self._show_card(card, self.pages.mapToGlobal(QPoint((self.pages.width() - 620) // 2, 10)))

    def _next_part(self):
        parts = [part for part in (self.folder, self.canvas, self.source.editor, self.bench.words) if part.isVisible()]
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
