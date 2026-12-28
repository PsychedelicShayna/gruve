"""The post-processor editor: the files, the graph beside its source, and a place to try it.

    files │ graph           │ source
          │                 │
          │ try             │ the code of the selected node, if it is written elsewhere

The graph and the source show the same file. A change on the canvas is written into the source at
once, and what is typed in the source is drawn on the canvas as soon as it can be read. Selecting a
node marks where it is placed and where its code is, and putting the cursor on a line of the source
selects the node. Nothing is written to disk until Save.
"""
from dataclasses import fields
import inspect
from pathlib import Path

from PySide6.QtCore import QEvent, QPoint, QPointF, QSignalBlocker, Qt, QTimer
from PySide6.QtGui import QCursor, QKeySequence, QShortcut
from PySide6.QtWidgets import (QHBoxLayout, QInputDialog, QLabel, QMenu, QMessageBox, QPushButton, QSplitter, QVBoxLayout,
                               QWidget)

from ...shape.post import prelude
from ...shape.post.folders import Inside, function_lines
from ...shape.post.wiring import GATES, Node
from . import theme
from .canvas import Canvas
from .document import Document, Refused
from .files import Files, folder_state
from .palette import Palette, placeable
from .source import ModelForm, Source, find_call, write_call
from .trying import Trying
from .using import Using

LIBRARY = Path(prelude.__file__).resolve()
MENU_GROUPS = ('Text', 'Models', 'Decisions', 'Doing something')
EMPTY = 'No post-processor is open.\nMake one here, or choose New for an example to start from.'
BROKEN = 'The source has a mistake, marked on its line.\nThe graph waits until it can be read again.'


class Buffer:
    """A file open in the editor that is not the graph on the canvas: nodes for many graphs, a prompt."""

    def __init__(self, path):
        self.path = path
        self.saved = self.text = path.read_text(encoding='utf-8')

    @property
    def unsaved(self):
        return self.text != self.saved

    def save(self):
        self.path.write_text(self.text, encoding='utf-8')
        self.saved = self.text

    def reload(self):
        self.saved = self.text = self.path.read_text(encoding='utf-8')


def on_disk(held):
    """What the file of something open holds now, or None if it cannot be read."""
    try:
        return held.path.read_text(encoding='utf-8')
    except (OSError, ValueError):
        return None


def defined_at(value):
    """(file, line) where a node or any other name is written, or None."""
    origin = getattr(value, 'origin', None)
    if origin:
        return Path(origin[0]), origin[1]
    target = getattr(value, 'fn', value)
    try:
        target = inspect.unwrap(target)
        lines, first = inspect.getsourcelines(target)
        below = next((i for i, line in enumerate(lines) if line.lstrip().startswith(('def ', 'class ', 'async def '))), 0)
        return Path(inspect.getsourcefile(target)), first + below
    except (TypeError, OSError):
        return None


def asks_model(node):
    """The Model a node asks if it is given none, or None if it asks no model."""
    try:
        default = inspect.signature(node.fn).parameters['model'].default
    except (KeyError, TypeError, ValueError):
        return None
    return default if isinstance(default, prelude.Model) else None


def test_answers(node):
    """The answers a decision node can be told to give in a test, or None if it is not one."""
    if node.kind != 'decide' or node.name not in ('judge', 'score'):
        return None
    return list(node.outputs) if node.name == 'judge' else [1.0, 0.75, 0.5, 0.25, 0.0]


def _caption(text):
    label = QLabel(text)
    label.setObjectName('caption')
    label.setFont(theme.font(11, 600))
    return label


class _Banner(QLabel):
    """A line above the canvas that can be clicked."""

    def __init__(self, name, clicked):
        super().__init__()
        self.setObjectName(name)
        self.setFont(theme.font(13))
        self.setWordWrap(True)
        self.setCursor(Qt.PointingHandCursor)
        self.clicked = clicked
        self.hide()

    def mousePressEvent(self, event):
        self.clicked()


class _Where(QLabel):
    """A path in one line. If it does not fit, its beginning is left out, not its end."""

    def __init__(self, path):
        super().__init__()
        self.path = path
        self.setObjectName('muted')
        self.setFont(theme.mono(11))
        self.setMinimumWidth(40)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.setText(self.fontMetrics().elidedText(self.path, Qt.ElideLeft, self.width()))


class Window(QWidget):
    def __init__(self, home):
        super().__init__()
        self.home = home
        self.documents, self.buffers = {}, {}
        self.document = None      # The post-processor on the canvas.
        self.buffer = None        # The other file in the editor, if it does not show the one on the canvas.
        self.view = 'graph'       # What the editor shows: graph or file.
        self.came_from = []       # The post-processors that were entered to get here.
        self.takes = {}           # Graph file -> its last run.
        self.runs = {}            # Graph file -> what the Try list showed for that run.
        self.peeked = None        # What the strip under the source shows: (name, file, line, whether it is the library).
        self._drawn = None        # The graph file the canvas shows.
        self.said = []            # Everything the window told the user, newest last.
        self._editor_key = None
        self._running = None
        self._seen = None         # The folder as it was when it was last looked at.
        self.finder = self.menu = self.form = self.using = None
        self.setWindowTitle('GRUVE  ·  Post-processors')
        self.resize(1680, 1020)
        self._build()
        self._wire()
        self._refresh()

    # Building.

    def _build(self):
        self.files = Files(self.home)
        self.canvas = Canvas()
        self.trying = Trying()
        self.source = Source(self._names)
        self.source.asset_names = self._asset_names
        self.peek = Source(self._names)

        # The bar.
        self.back = QPushButton('‹  Back')
        self.back.setObjectName('quiet')
        self.back.setToolTip('Back to the post-processor this one is placed in  (Alt+Left)')
        self.crumb = QLabel()
        self.crumb.setTextFormat(Qt.RichText)
        self.crumb.setFont(theme.font(15))
        self.state = QLabel()
        self.state.setFont(theme.font(12))
        self.use_button = QPushButton('Use…')
        self.use_button.setToolTip('The command that runs this post-processor, and the way into GRUVE dictation.')
        self.save_button = QPushButton('Save')
        self.save_button.setToolTip('Write every change to disk  (Ctrl+S).\nThe saved file is what dictation and the command run.')
        bar = QWidget()
        bar.setObjectName('bar')
        bar.setFixedHeight(50)
        row = QHBoxLayout(bar)
        row.setContentsMargins(14, 0, 12, 0)
        row.setSpacing(8)
        row.addWidget(self.back)
        row.addWidget(self.crumb)
        row.addStretch(1)
        for part in (self.state, self.use_button, self.save_button):
            row.addWidget(part)

        # The left side: the folder as it is on disk.
        self.new_button = QPushButton('New')
        self.new_button.setObjectName('quiet')
        new = QMenu(self.new_button)
        self.files.add_new(new)
        self.new_button.setMenu(new)
        where = _Where(str(self.home.root).replace(str(Path.home()), '~', 1))
        where.setToolTip(f'{self.home.root}\nThe tree shows this folder and nothing else.')
        left = QWidget()
        left.setObjectName('side')
        left.setMinimumWidth(154)
        side = QVBoxLayout(left)
        side.setContentsMargins(10, 8, 8, 8)
        side.setSpacing(5)
        head = QHBoxLayout()
        head.addWidget(_caption('FILES'))
        head.addStretch(1)
        head.addWidget(self.new_button)
        side.addLayout(head)
        side.addWidget(self.files, 1)
        side.addWidget(where)

        # The middle: the graph, and trying it.
        self.problem = _Banner('problem', self._go_to_problem)
        self.notice = _Banner('notice', self._go_to_notice)
        middle = QWidget()
        column = QVBoxLayout(middle)
        column.setContentsMargins(0, 0, 0, 0)
        column.setSpacing(0)
        banners = QVBoxLayout()
        banners.setContentsMargins(10, 0, 10, 0)
        banners.setSpacing(6)
        banners.addWidget(self.problem)
        banners.addWidget(self.notice)
        column.addLayout(banners)
        column.addWidget(self.canvas, 1)
        center = QSplitter(Qt.Vertical)
        center.addWidget(middle)
        center.addWidget(self.trying)
        center.setSizes([610, 360])
        self.start = QPushButton('New post-processor', self.canvas)
        self.start.setObjectName('primary')
        self.toast = QLabel(self.canvas)
        self.toast.setFont(theme.font(13))
        self.toast.setWordWrap(True)
        self.toast.hide()
        self._toast_timer = QTimer(self)
        self._toast_timer.setSingleShot(True)
        self._toast_timer.timeout.connect(self.toast.hide)

        # The right side: the source, and under it the code of the selected node if it is written elsewhere.
        self.file_label = QLabel()
        self.file_label.setTextFormat(Qt.RichText)
        self.file_label.setFont(theme.mono(12))
        self.to_graph = QPushButton()
        self.to_graph.setObjectName('quiet')
        editor = QWidget()
        editor.setObjectName('right')
        under = QVBoxLayout(editor)
        under.setContentsMargins(0, 0, 0, 0)
        under.setSpacing(0)
        head = QHBoxLayout()
        head.setContentsMargins(14, 6, 8, 6)
        head.addWidget(self.file_label, 1)
        head.addWidget(self.to_graph)
        under.addLayout(head)
        under.addWidget(self.source, 1)
        self.peek_label = QLabel()
        self.peek_label.setTextFormat(Qt.RichText)
        self.peek_label.setFont(theme.mono(12))
        self.peek_action = QPushButton()
        self.peek_action.setObjectName('quiet')
        self.peek_panel = QWidget()
        self.peek_panel.setObjectName('right')
        below = QVBoxLayout(self.peek_panel)
        below.setContentsMargins(0, 0, 0, 0)
        below.setSpacing(0)
        head = QHBoxLayout()
        head.setContentsMargins(14, 6, 8, 6)
        head.addWidget(self.peek_label, 1)
        head.addWidget(self.peek_action)
        below.addLayout(head)
        below.addWidget(self.peek, 1)
        self.right = QSplitter(Qt.Vertical)
        self.right.addWidget(editor)
        self.right.addWidget(self.peek_panel)
        self.right.setSizes([640, 330])
        self.right.setCollapsible(0, False)
        self.peek_panel.hide()

        across = QSplitter(Qt.Horizontal)
        for part in (left, center, self.right):
            across.addWidget(part)
            across.setStretchFactor(across.indexOf(part), 1)
        across.setSizes([230, 830, 620])   # Share the space with the source even on a narrow tile.
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(0)
        layout.addWidget(bar)
        layout.addWidget(across, 1)
        self._typing = QTimer(self)
        self._typing.setSingleShot(True)
        self._typing.setInterval(300)

    def _wire(self):
        self.files.opened.connect(self.open)
        self.files.moved.connect(self._files_moved)
        self.files.changed.connect(self._files_changed)
        self.files.refused.connect(self.say)
        self.files.use_wanted.connect(self.use)
        canvas = self.canvas
        canvas.selected.connect(self._selected_on_canvas)
        canvas.moved.connect(self._moved)
        canvas.connect_wanted.connect(lambda source, output, target: self._do(
            lambda: self.document.connect(source, output, target)))
        canvas.add_wanted.connect(self._add_wanted)
        canvas.insert_wanted.connect(self._insert_wanted)
        canvas.remove_wanted.connect(self._remove)
        canvas.open_wanted.connect(self.go_to_code)
        canvas.rename_wanted.connect(self._ask_name)
        canvas.gate_wanted.connect(self._gate_menu)
        canvas.menu_wanted.connect(self._canvas_menu)
        self.trying.picked.connect(self.canvas.select_node)
        self.trying.asked.connect(self._flush_typing)
        self.trying.started.connect(self._run_started)
        self.trying.event.connect(self._run_event)
        self.trying.done.connect(self._run_done)
        self.source.edited.connect(self._typed)
        self.source.save_wanted.connect(self.save)
        self.source.undo_wanted.connect(self.undo)
        self.source.redo_wanted.connect(self.redo)
        self.source.line_chosen.connect(self._line_chosen)
        self._typing.timeout.connect(self._apply_typing)
        self.back.clicked.connect(self.go_back)
        self.use_button.clicked.connect(lambda: self.use())
        self.save_button.clicked.connect(self.save)
        self.to_graph.clicked.connect(self._to_graph)
        self.peek_action.clicked.connect(self._peek_acted)
        self.start.clicked.connect(lambda: self.files.new('graph'))
        for keys, action in (('F5', self.trying.toggle), ('Ctrl+Return', self.trying.toggle), ('Ctrl+S', self.save),
                             (QKeySequence.Undo, self.undo), (QKeySequence.Redo, self.redo),
                             ('Alt+Left', self.go_back), ('Ctrl+N', lambda: self.files.new('graph'))):
            QShortcut(QKeySequence(keys), self, action)

    # Opening.

    def open(self, path, line=None):
        """Show a file: a post-processor on the canvas and in the editor, anything else in the editor."""
        self.look_again()
        path = Path(path)
        if self.home.is_graph(path) or path in self.documents:
            self.open_graph(path)
            if line:
                self.source.go_to(line)
        elif path.is_file():
            self.open_file(path, line)

    def open_graph(self, path, entered=False):
        self._flush_typing()
        path = Path(path)
        if not entered:
            self.came_from.clear()
        if path not in self.documents:
            self.documents[path] = Document(self.home, path)
        self.document = self.documents[path]
        self.document.refresh()
        self.view, self.buffer = 'graph', None
        self.canvas.scene().clearSelection()
        self._refresh(keep_view=False)
        self.files.select(path)
        if path in self.takes and not self.document.problems:
            self.canvas.show_take(self.takes[path])
        self.trying.show_kept(self.runs.get(path))

    def open_file(self, path, line=None):
        self._flush_typing()
        path = Path(path)
        if path not in self.buffers:
            try:
                self.buffers[path] = Buffer(path)
            except (OSError, ValueError) as error:
                return self.say(f'{path.name} cannot be shown as text: {error}')
        self.buffer, self.view = self.buffers[path], 'file'
        self._show_editor(line)
        self._show_bar()
        self.files.select(path)

    def go_to_code(self, name):
        """Go where the code of a placed node can be changed. A post-processor inside is opened on the canvas."""
        placed = self.document.placed(name) if self.document else None
        if placed is None:
            return
        node = placed.node
        if isinstance(node, Inside):
            outer = self.document.path
            take = self.takes.get(outer)
            step = take.steps.get(name) if take is not None else None
            self._forget_run(node.path)
            if step is not None and step.inside:
                self.takes[node.path] = step.inside[-1]
                self.runs[node.path] = self.trying.kept_from(
                    step.inside[-1], f'What {node.name} did inside the last run of {self.home.name_of(outer)}')
            self.came_from.append(outer)
            return self.open_graph(node.path, entered=True)
        own = self.document.lines_of(node.name)
        self._to_graph()
        if own:
            self.source.go_to(own[1], 4)
        elif placed.where:
            self.source.go_to(placed.where.line, placed.where.column)
        self.source.setFocus()

    def go_back(self):
        if self.came_from:
            inner = self.document.path if self.document is not None else None
            self.open_graph(self.came_from.pop(), entered=True)
            self.takes.pop(inner, None)   # What it did inside belongs to the run of the one around it.
            self.runs.pop(inner, None)

    def _to_graph(self):
        if self.view == 'graph':
            return
        self._flush_typing()
        self.view, self.buffer = 'graph', None
        self._show_editor()
        self._show_bar()
        self._show_selection()

    def use(self, path=None):
        """Show how the post-processor is run outside the editor."""
        self._flush_typing()
        path = Path(path) if path else self.document.path if self.document is not None else None
        if path is None:
            return
        document = self.documents.get(path)
        self.using = Using(self.home, path, bool(document and document.unsaved), self)
        self.using.open()

    # Showing.

    def _names(self):
        if self.document is not None and self.document.loaded.names:
            names = self.document.loaded.names
        else:
            names = {name: getattr(prelude, name) for name in prelude.__all__}
        return {name: value for name, value in names.items() if not name.startswith('_')}

    def _asset_names(self):
        path = self._editor_path()
        return self.home.assets(path.parent) if path is not None else []

    def _editor_path(self):
        if self.view == 'file' and self.buffer is not None:
            return self.buffer.path
        return self.document.path if self.document is not None else None

    def _refresh(self, keep_view=True):
        document = self.document
        path = document.path if document is not None else None
        broken = document is not None and (bool(document.problems) or document.graph is None)
        if not broken or path != self._drawn:
            # A source with a mistake gives no graph, or half of one. The canvas then keeps the last
            # graph that could be read, behind a veil, so a slip while typing does not empty it.
            # Restoring the selection during a redraw must not switch away from an open prompt.
            with QSignalBlocker(self.canvas):
                self.canvas.show_graph(document if not broken else None, keep_view and path == self._drawn)
            self._drawn = path
        self.canvas.set_stale(broken)
        self.canvas.hint = EMPTY if document is None else BROKEN if broken else ''
        self.start.setVisible(document is None)
        self._place_start()
        self.canvas.viewport().update()
        has_graph = not broken and document is not None
        self.trying.set_graph(document.graph if has_graph else None, document.order() if has_graph else self.trying.order)
        self._show_editor()
        self._show_problems()
        self._show_bar()
        self._show_selection()

    def _place_start(self):
        self.start.adjustSize()
        self.start.move((self.canvas.width() - self.start.width()) // 2, self.canvas.height() // 2 + 44)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self._place_start()

    def showEvent(self, event):
        super().showEvent(event)
        QTimer.singleShot(0, self._place_start)

    def _selected_on_canvas(self, chosen):
        if chosen is not None and self.view != 'graph':
            self._to_graph()   # The graph is being looked at: its source belongs beside it again.
        self._show_selection()

    def _show_selection(self):
        """Mark the selected node in the source: where it is placed and where its code is. Code that is
        written elsewhere is shown under the source."""
        document = self.document
        ranges, peeked = [], None
        nodes, edges = self.canvas.selection()
        if (document is not None and document.graph is not None and not document.problems
                and len(nodes) == 1 and not edges and nodes[0] != 'heard'):
            placed = document.placed(nodes[0])
            if placed is not None:
                if placed.where is not None and placed.where.file == str(document.path):
                    ranges.append((placed.where.line, placed.where.end_line))
                own = document.lines_of(placed.node.name)
                if own:
                    ranges.append(own)
                else:
                    peeked = self._code_elsewhere(placed.node)
        if self.view == 'graph':
            self.source.mark_node(ranges)
            if ranges and not self.source.hasFocus():
                self.source.show_lines(*ranges[-1])
        else:
            self.source.mark_node([])
        self._show_peek(peeked)

    def _code_elsewhere(self, node):
        """(name, file, line, code) of a node whose code is not in the open file, or None."""
        where = defined_at(node)
        if where is None or (self.document is not None and where[0] == self.document.path):
            return None
        path, line = where
        try:
            text = path.read_text(encoding='utf-8')
        except (OSError, ValueError):
            return None
        if isinstance(node, Inside):
            return node.name, path, 1, text.rstrip('\n')
        found = function_lines(text, node.name)
        if found is None:
            return None
        return node.name, path, found[0], '\n'.join(text.split('\n')[found[0] - 1:found[1]])

    def _show_peek(self, peeked):
        self.peek_panel.setVisible(peeked is not None)
        was = self.peeked[:2] if self.peeked else None
        if peeked is None:
            self.peeked = None
            return
        name, path, line, code = peeked
        library = path == LIBRARY
        inside = self.home.is_graph(path)
        self.peeked = (name, path, line, library)
        place = 'the library that comes with GRUVE' if library else self.home.shown(path)
        self.peek_label.setText(f'<b>{name}</b>  <span style="color:{theme.MUTED}">'
                                f'{"is the post-processor" if inside else "is written in"} {place}</span>')
        self.peek_action.setText('Change a copy' if library else f'Open {path.name}')
        self.peek_action.setVisible(not library or not self.document.missing_for(code))
        self.peek_action.setToolTip('Write this code into the file above, where you can change it.\n'
                                    'It keeps its name, so this graph uses your copy from then on.' if library
                                    else 'Go inside it' if inside else 'Show this file in the editor, to change it there.')
        self.peek.show_text(code, read_only=True)
        self.peek.verticalScrollBar().setValue(0)
        if (name, path) != was:   # As tall as the code it shows, up to half of the column.
            lines = code.count('\n') + 2
            all_of_it = sum(self.right.sizes()) or self.right.height()
            tall = min(lines * self.peek.fontMetrics().lineSpacing() + 62, all_of_it // 2)
            self.right.setSizes([all_of_it - tall, tall])

    def _peek_acted(self):
        if self.peeked is None:
            return
        name, path, line, library = self.peeked
        if library:
            return self.adopt(name)
        nodes, _ = self.canvas.selection()
        if self.home.is_graph(path) and nodes:
            return self.go_to_code(nodes[0])
        self.open_file(path, line)

    def adopt(self, name):
        """Copy the code of a library node into the open file, and go to it."""
        peeked = self._code_elsewhere(self._names().get(name))
        if peeked is None or not self._do(lambda: self.document.adopt(name, peeked[3])):
            return
        self.source.go_to(self.document.lines_of(name)[0])
        self.say(f'{name} is now written in {self.document.path.name}. Change it as you like.')

    def _line_chosen(self, line):
        """The cursor was put on a line of the source: select the node that is placed or written there."""
        document = self.document
        if self.view != 'graph' or document is None or document.graph is None or document.problems:
            return
        found = next((placed.name for placed in document.graph.placed if placed.where is not None
                      and placed.where.file == str(document.path) and placed.where.line <= line <= placed.where.end_line), None)
        if found is None:
            inside = next((name for name, (first, last) in document.functions.items() if first <= line <= last), None)
            found = next((placed.name for placed in document.graph.placed if placed.node.name == inside), None)
        if found is not None and self.canvas.selection() != ([found], []):
            self.canvas.select_node(found)

    def _show_editor(self, line=None):
        source, document = self.source, self.document
        if self.view == 'file' and self.buffer is not None:
            key, text = ('file', self.buffer.path), self.buffer.text
        elif document is not None:
            self.view = 'graph'
            key, text = ('graph', document.path), document.text
        else:
            key, text = None, ''
        self.right.setVisible(key is not None)
        source.own_undo = key is None or key[0] != 'graph'
        if key != self._editor_key:
            source.mark_node([])
            source.show_text(text, key is None, line)
            self._editor_key = key
        else:
            source.set_text_keeping_place(text)
            if line:
                source.go_to(line)
        problems = document.problems if document is not None else []
        source.show_problems({problem.line: problem.message for problem in problems
                              if problem.line and key is not None and Path(problem.path) == key[1]})
        self._show_file_label()

    def _show_file_label(self):
        document = self.document
        held = self.buffer if self.view == 'file' and self.buffer is not None else document
        name = self.home.shown(held.path) if held is not None else ''
        mark = f'  <span style="color:{theme.GOLD}">● not saved</span>' if held is not None and held.unsaved else ''
        self.file_label.setText(f'<span style="color:{theme.MUTED}">{name}</span>{mark}')
        self.to_graph.setVisible(document is not None and self.view != 'graph')
        self.to_graph.setText(f'‹  {document.path.name}' if document is not None else '')

    def _show_problems(self):
        document = self.document
        problems = document.problems if document is not None else []
        self.problem.setVisible(bool(problems))
        if problems:
            more = f'    and {len(problems) - 1} more' if len(problems) > 1 else ''
            self.problem.setText(f'{problems[0]}{more}')
            self.problem.setToolTip('\n'.join(map(str, problems)) + '\n\nClick to go there.')
        why = document.loaded.cannot_rewrite if document is not None else ''
        beside = document.loaded.beside if document is not None and not why else []
        if beside:
            why = f'{beside[0]}    {document.path.name} does not use that file, and runs without it.'
        self.notice.setVisible(bool(why) and not problems)
        self.notice.setText(why)
        self.notice.setCursor(Qt.PointingHandCursor if beside else Qt.ArrowCursor)
        self.notice.setToolTip('Click to go there.' if beside else '')

    def unsaved(self):
        """Every open file with changes that are not on disk."""
        return [held for held in (*self.documents.values(), *self.buffers.values()) if held.unsaved]

    def _show_bar(self):
        document = self.document
        self.back.setVisible(bool(self.came_from))
        waiting = self.unsaved()
        if document is None:
            self.crumb.setText(f'<span style="color:{theme.MUTED}">Post-processors</span>')
        else:
            *folders, last = self.home.shown(document.path).split('/')
            between = f' <span style="color:{theme.FAINT}">/</span> '
            lead = ''.join(f'<span style="color:{theme.MUTED}">{part}</span>{between}' for part in folders)
            entered = ''.join(f'<span style="color:{theme.FAINT}">{self.home.name_of(path)}  ›  </span>'
                              for path in self.came_from)
            self.crumb.setText(f'{entered}{lead}<b>{last}</b>')
        shown = document is not None or self.buffer is not None
        self.state.setVisible(shown)
        self.state.setText(', '.join(held.path.name for held in waiting) + '  not saved' if waiting else 'Saved')
        self.state.setStyleSheet(f'color:{theme.GOLD if waiting else theme.MUTED};')
        self.use_button.setVisible(document is not None)
        self.save_button.setVisible(shown)
        self.save_button.setEnabled(bool(waiting))
        self.save_button.setObjectName('primary' if waiting else '')
        self.save_button.style().unpolish(self.save_button)
        self.save_button.style().polish(self.save_button)

    def say(self, message, kind='notice'):
        """Tell the user something for a few seconds, at the foot of the canvas."""
        self.said.append(message)
        shade, ground, border = ((theme.RED, '#2a1d24', '#5d343b') if kind == 'problem'
                                 else (theme.GOLD, '#2a2618', '#5a4d25'))
        self.toast.setStyleSheet(f'color:{shade}; background:{ground}; border:1px solid {border}; '
                                 'border-radius:9px; padding:8px 14px;')
        self.toast.setText(message)
        self.toast.setFixedWidth(min(560, max(240, self.canvas.width() - 80)))
        self.toast.adjustSize()
        self.toast.move((self.canvas.width() - self.toast.width()) // 2, self.canvas.height() - self.toast.height() - 22)
        self.toast.show()
        self.toast.raise_()
        self._toast_timer.start(5200)

    def _go_to_notice(self):
        loaded = self.document.loaded if self.document is not None else None
        if loaded is not None and not loaded.cannot_rewrite and loaded.beside and Path(loaded.beside[0].path).is_file():
            self.open_file(Path(loaded.beside[0].path), loaded.beside[0].line)

    def _go_to_problem(self):
        problems = self.document.problems if self.document is not None else []
        if problems:
            path = Path(problems[0].path)
            if path == self.document.path:
                self._to_graph()
                if problems[0].line:
                    self.source.go_to(problems[0].line)
            elif path.is_file():
                self.open_file(path, problems[0].line)
            self.source.setFocus()

    # Typing, saving and undoing.

    def _typed(self):
        if self.view == 'file' and self.buffer is not None:
            self.buffer.text = self.source.toPlainText()
            self._show_file_label()
            self._show_bar()
        elif self.view == 'graph':
            self._typing.start()

    def _apply_typing(self):
        document = self.document
        if self.view != 'graph' or document is None:
            return
        text = self.source.toPlainText()
        if text != document.text:
            document.set_text(text)
            self._forget_run(document.path)
            self._refresh()

    def _flush_typing(self):
        if self._typing.isActive():
            self._typing.stop()
            self._apply_typing()

    def save(self):
        """Write every change to disk. A file that another program has changed since is asked about first."""
        self._flush_typing()
        missing, newer = [], []
        for held in self.unsaved():
            path = held.path
            if path.is_symlink() or not path.resolve().is_relative_to(self.home.root):
                return self.say(f'{path.name} no longer points to a regular file here. Your draft is still open.', 'problem')
            if not path.exists():
                missing.append(held)
            elif not path.is_file() or (text := on_disk(held)) is None:
                return self.say(f'Cannot read {path.name}. Your draft is still open.', 'problem')
            elif text != held.saved:
                newer.append(held)
        if missing:
            names = ', '.join(self.home.shown(held.path) for held in missing)
            answer = QMessageBox.question(
                self, 'Recreate missing files?',
                f'{names} disappeared from the folder. Save creates the missing files again from your drafts.',
                QMessageBox.Save | QMessageBox.Cancel, QMessageBox.Cancel)
            if answer != QMessageBox.Save:
                return
        if newer:
            names = ', '.join(held.path.name for held in newer)
            answer = QMessageBox.question(
                self, 'Changed by another program',
                f'{names}: another program has changed the file since it was opened here.\n\n'
                'Save writes what is here over it. Discard takes the file as it is now; undo brings back what was here.',
                QMessageBox.Save | QMessageBox.Discard | QMessageBox.Cancel, QMessageBox.Cancel)
            if answer not in (QMessageBox.Save, QMessageBox.Discard):
                return
            if answer == QMessageBox.Discard:
                self._take_from_disk(newer)
        waiting = self.unsaved()
        try:
            for held in waiting:
                if held in missing:
                    held.path.parent.mkdir(parents=True, exist_ok=True)
                    with held.path.open('x', encoding='utf-8') as file:
                        file.write(held.text)
                    held.saved = held.text
                else:
                    held.save()
        except OSError as error:
            return self.say(str(error), 'problem')
        if not waiting:
            return
        self.home.forget()
        if self.document is not None:   # What was saved may be a node or a prompt the graph uses.
            self.document.refresh()
            if any(held is not self.document for held in waiting):
                self._forget_run(self.document.path)
        self.files.refresh()
        self._refresh()
        self._seen = folder_state(self.home.root)

    def _take_from_disk(self, changed):
        for held in changed:
            held.reload()
            self._forget_run(held.path)
        if self.document is not None:
            self.document.refresh()
        self._refresh()

    def changeEvent(self, event):
        super().changeEvent(event)
        if event.type() == QEvent.ActivationChange and self.isActiveWindow():
            self.look_again()

    def look_again(self):
        """Another program may have changed the folder while this window was behind: show what is there now.

        A file with changes here that are not saved is left as it is. Save asks which of the two to keep.
        """
        now = folder_state(self.home.root)
        if now == self._seen:
            return
        touched = {Path(folder) / name for folder, name, *_ in set(now) ^ set(self._seen or ())}
        touched = {path for path in touched if not path.is_dir()}   # A folder changes whenever something in it does.
        self._flush_typing()
        changed = [held for held in (*self.documents.values(), *self.buffers.values()) if on_disk(held) not in (None, held.saved)]
        self._take_from_disk([held for held in changed if not held.unsaved])
        document = self.document
        if document is not None and any(path != document.path and path.parent in self.home.folders_above(document.path.parent)
                                        for path in touched):
            self._forget_run(document.path)   # A file it may take names from is not what it was when it ran.
        self._files_changed(None)
        if both := [held.path.name for held in changed if held.unsaved]:
            self.say(f'{", ".join(both)}: another program has changed the file, and it has changes here that are not saved. '
                     'Save asks which to keep.')

    def undo(self):
        self._step(lambda document: document.undo())

    def redo(self):
        self._step(lambda document: document.redo())

    def _step(self, step):
        self._flush_typing()
        if self.document is not None and step(self.document):
            self._forget_run(self.document.path)
            self._to_graph()
            self._refresh()

    # Changes from the canvas.

    def _do(self, change):
        """Make a change to the graph and draw it again. A change that is refused is said, and nothing else happens."""
        if self.document is None:
            return False
        self._flush_typing()
        try:
            change()
        except Refused as error:
            self.say(str(error))
            return False
        self._forget_run(self.document.path)
        self._to_graph()
        self._refresh()
        return True

    def _may_change(self):
        document = self.document
        if document is None:
            return False
        why = (f'Put the source right first: {document.problems[0]}' if document.problems or document.graph is None
               else document.loaded.cannot_rewrite)
        if why:
            self.say(why)
        return not why

    def _moved(self, places):
        if self.document is None:
            return
        self._flush_typing()
        self.document.move(places)
        self._show_editor()
        self._show_bar()

    def _on_screen(self, where):
        return self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(where))

    def _after(self, where, source=None, output=None):
        """A way to place a node at `where`, fed by `source`: what a menu or the list calls with its text."""
        return lambda text, above=(): self.add(text, where, source, output, above)

    def _into(self, key):
        return lambda text, above=(): self.insert(text, key, above)

    def _add_wanted(self, where, source, output):
        fed = (source + (f'.{output}' if output else '')) if source else None
        self._ask_node(self._after(where, source, output), f'Add a node fed by {fed}' if fed else 'Add a node',
                       self._on_screen(where) - QPoint(0, 20))

    def _insert_wanted(self, key):
        source, output, target = key
        middle = self.canvas.room_in(key)['']
        self._ask_node(self._into(key), f'Put a node between {source} and {target}',
                       self._on_screen(QPointF(*middle)))

    def _ask_node(self, place, title, spot=None):
        """Open the list of every node that can be placed. `place` gets what is chosen."""
        if not self._may_change():
            return
        spot = spot if spot is not None else QCursor.pos()
        self.finder = Palette(self._names(), self, title)
        self.finder.chosen.connect(lambda text: place(text))
        self.finder.write_wanted.connect(lambda name: self.write_function(place, name))
        theme.place_on_screen(self.finder, spot.x(), spot.y())
        self.finder.show()
        self.finder.find.setFocus()

    def add(self, text, where, source=None, output=None, above=()):
        """Place a node written as `text` with its left side at the scene point `where`."""
        made = []
        place = (round(where.x() / 10) * 10, round(where.y() / 10) * 10 - 30)
        return self._placed(made, lambda: made.append(self.document.add(text, place, source, output, above)))

    def insert(self, text, key, above=()):
        """Place a node written as `text` into the edge `key`, moving what is behind it to make room."""
        made = []
        places = self.canvas.room_in(key)
        return self._placed(made, lambda: made.append(self.document.insert(text, *key, places, above)))

    def _placed(self, made, change):
        if not self._may_change() or not self._do(change):
            return None
        self.canvas.select_node(made[0])
        self.canvas.setFocus()
        return made[0]

    def write_function(self, place, name=''):
        """Write a new function into the file and place it as a node, with the cursor in its body."""
        if not self._may_change():
            return None
        if not name:
            name, ok = QInputDialog.getText(self, 'New Python node', 'The name of your function:', text='my_node')
            if not ok or not name.strip():
                return None
        name = name.strip()
        try:
            stub = self.document.function_stub(name)
        except Refused as error:
            self.say(str(error))
            return None
        made = place(name, stub)
        if made:
            self.source.go_to(self.document.lines_of(name)[1], 4)
            self.source.setFocus()
        return made

    def _remove(self, nodes, edges):
        def change():
            if nodes:
                self.document.remove(nodes)
            for source, output, target in edges:
                if source not in nodes and target not in nodes:
                    self.document.disconnect(source, output, target)
        self._do(change)

    def _rename(self, old, new):
        if self._do(lambda: self.document.rename(old, new)):
            self.canvas.select_node(new)

    def _ask_name(self, name):
        new, ok = QInputDialog.getText(self, 'Rename', 'A name for what this node gives:', text=name)
        if ok and new.strip():
            self._rename(name, new.strip())

    def choose_model(self, name, where=None):
        """Open the form of the Model a node asks. Choosing in it writes the node again."""
        if not self._may_change():
            return
        text = self.document.spec(name).text
        if 'Model(' not in text:
            default = asks_model(self.document.placed(name).node)
            if default is None:
                return self.say(f'{name} asks no model.')
            written = write_call(type(default), {part.name: getattr(default, part.name) for part in fields(default)})
            text = (f'{text[:-1]}{"" if text[:-1].endswith("(") else ", "}model={written})' if text.endswith(')')
                    else f'{text}(model={written})')
        found = find_call(text, text.find('Model(') + 1)
        if found is None:
            return self.say('The Model of this node is written in a way the form cannot read. Change it in the source.')
        span = [found[0], found[1]]

        def chose(written):
            nonlocal text
            text = text[:span[0]] + written + text[span[1]:]
            span[1] = span[0] + len(written)
            self._do(lambda: self.document.set_node_text(name, text))
        self.form = ModelForm(found[2], found[3], self)
        self.form.chosen.connect(chose)
        where = where if where is not None else QCursor.pos()
        theme.place_on_screen(self.form, where.x(), where.y() + 12)
        self.form.show()

    def _gates_into(self, menu, name):
        menu.setFont(theme.mono(12))
        chosen = self.document.spec(name).gate
        for gate, about in GATES.items():
            action = menu.addAction(f'{gate:<7} {about}')
            action.setCheckable(True)
            action.setChecked(gate == chosen)
            action.triggered.connect(lambda _=False, g=gate: self._do(lambda: self.document.set_gate(name, g)))

    def _gate_menu(self, name, where):
        if not self._may_change():
            return
        self.menu = QMenu(self)
        self._gates_into(self.menu, name)
        self.menu.popup(where)

    def _add_into(self, menu, place, title):
        """The ways to add a node, as entries of `menu`: found by typing, picked by kind, or written new."""
        names = self._names()
        mine = [name for name, node in placeable(names) if getattr(prelude, name, None) is not node]
        menu.addAction('Find a node, or type one…', lambda: self._ask_node(place, title))
        for heading, members in (('Yours', mine), *((group, found) for group, _, found in prelude.GROUPS
                                                    if group in MENU_GROUPS)):
            nodes = [name for name in members if isinstance(names.get(name), Node)]
            if nodes:
                sub = theme.submenu(menu, heading)
                for name in nodes:
                    about = ' '.join((names[name].__doc__ or '').split('\n\n')[0].split())
                    sub.addAction(f'{name}    {about[:60]}{"…" if len(about) > 60 else ""}',
                                  lambda n=name: place(n))
        menu.addAction('New Python node…', lambda: self.write_function(place))

    def _canvas_menu(self, what, where):
        document = self.document
        if document is None or document.graph is None:
            return
        menu = QMenu(self)
        kind, key = what
        if kind == 'node' and key != 'heard':
            placed = document.placed(key)
            node = placed.node
            if node.kind == 'graph':
                menu.addAction('Go inside', lambda: self.go_to_code(key))
            self._add_into(theme.submenu(menu, 'Add after it'), self._after(*self.canvas.place_after_selection()),
                           f'Add a node fed by {key}')
            menu.addSeparator()
            menu.addAction('Rename…', lambda: self._ask_name(key))
            if asks_model(node) is not None:
                menu.addAction('Choose the model…', lambda: self.choose_model(key, where))
            if len(document.spec(key).inputs) > 1 or document.spec(key).gate != 'each':
                self._gates_into(theme.submenu(menu, 'When envelopes arrive'), key)
            answers = test_answers(node)
            if answers:
                told = theme.submenu(menu, 'In a test, answer')
                for answer in (None, *answers):
                    action = told.addAction('what the stand-in picks' if answer is None else str(answer))
                    action.setCheckable(True)
                    action.setChecked(self.trying.answers.get(key) == answer)
                    action.triggered.connect(lambda _=False, a=answer: self._answer(key, a))
            give = menu.addAction('Used as a node, the graph gives this', lambda: self._do(lambda: document.set_result(key)))
            give.setCheckable(True)
            give.setChecked(document.result == key)
            elsewhere = self._code_elsewhere(node) if not document.lines_of(node.name) else None
            if elsewhere is not None and elsewhere[1] == LIBRARY:
                if not document.missing_for(elsewhere[3]):
                    menu.addAction('Change a copy of its code', lambda: self.adopt(node.name))
            elif elsewhere is not None and node.kind != 'graph':
                menu.addAction(f'Open {elsewhere[1].name}', lambda: self.open_file(elsewhere[1], elsewhere[2]))
            menu.addSeparator()
            menu.addAction('Delete', lambda: self._remove([key], []))
        elif kind == 'node':
            self._add_into(menu, self._after(*self.canvas.place_after_selection()), 'Add a node fed by heard')
        elif kind == 'edge':
            source, _, target = key
            self._add_into(theme.submenu(menu, 'Put a node here'), self._into(key),
                           f'Put a node between {source} and {target}')
            if len(document.spec(target).inputs) > 1:
                self._gates_into(theme.submenu(menu, f'When envelopes arrive at {target}'), target)
            menu.addSeparator()
            menu.addAction('Delete this edge', lambda: self._remove([], [key]))
        else:
            self._add_into(menu, self._after(key), 'Add a node')
            menu.addSeparator()
            menu.addAction('Show the whole graph', self.canvas.center_on_graph)
        menu.popup(where if isinstance(where, QPoint) else where.toPoint())
        self.menu = menu

    # Trying it.

    def _forget_run(self, path):
        """The graph has changed: what its last run gave is no longer what it would give."""
        self.takes.pop(path, None)
        if self.runs.pop(path, None) is not None and self.document is not None and self.document.path == path:
            self.trying.show_kept(None)

    def _answer(self, name, value):
        if value is None:
            self.trying.answers.pop(name, None)
        else:
            self.trying.answers[name] = value

    def _run_started(self):
        self._running = self.document.path if self.document is not None else None
        self.takes.pop(self._running, None)
        self.runs.pop(self._running, None)
        self.canvas.clear_run()
        # The graph runs as its source shows it. Every other file it uses is read from disk.
        above = self.home.folders_above(self.document.path.parent) if self.document is not None else []
        others = [held.path.name for held in self.unsaved() if held is not self.document and held.path.parent in above]
        if others:
            self.say(f'{", ".join(others)} not saved: this run uses {"it" if len(others) == 1 else "them"} as last saved. '
                     'Ctrl+S saves everything.')

    def _run_event(self, event):
        if self.document is not None and self.document.path == self._running and not event.path:
            self.canvas.show_event(event)

    def _run_done(self, take):
        if self._running is not None:
            self.takes[self._running] = take
            self.runs[self._running] = self.trying.kept()
        self._running = None

    # The folder.

    def _files_moved(self, old, new):
        """A file or folder has another path. What is open from it stays open, with what is not saved."""
        self._flush_typing()
        def now(path):
            return new / path.relative_to(old) if path == old or old in path.parents else path
        for held in (self.documents, self.buffers):
            for path in [path for path in held if now(path) != path]:
                held[now(path)] = held.pop(path)
                held[now(path)].path = now(path)
        for kept in (self.takes, self.runs):
            for path in [path for path in kept if now(path) != path]:
                kept[now(path)] = kept.pop(path)
        self.came_from = [now(path) for path in self.came_from]
        self._drawn, self._running = (now(path) if path is not None else None for path in (self._drawn, self._running))

    def _files_changed(self, show):
        self._flush_typing()
        self.home.forget()
        for held in (self.documents, self.buffers):
            for path in [path for path, item in held.items() if not path.is_file() and not item.unsaved]:
                del held[path]
        if self.document is not None and self.document.path not in self.documents:
            self.document = None
            self.came_from.clear()
        if self.buffer is not None and self.buffer.path not in self.buffers:
            self.buffer, self.view = None, 'graph'
        self.came_from = [path for path in self.came_from if path.is_file()]
        self.files.refresh(select=show)
        if self.document is not None:
            self.document.refresh()
        self._refresh()
        if self.document is not None and self.document.path in self.takes and not self.document.problems:
            self.canvas.show_take(self.takes[self.document.path])   # The canvas was drawn again. Its last run still holds.
        self._seen = folder_state(self.home.root)
        if show is not None and Path(show).is_file():
            self.open(show)
        missing = [self.home.shown(held.path) for held in self.unsaved() if not held.path.is_file()]
        if missing:
            self.say(f'{", ".join(missing)} missing from disk. Your drafts are here. Save to recreate the files.')

    def closeEvent(self, event):
        self._flush_typing()
        waiting = self.unsaved()
        if waiting:
            names = ', '.join(held.path.name for held in waiting)
            answer = QMessageBox.question(self, 'Not saved', f'{names}: there are changes that are not saved.',
                                          QMessageBox.Save | QMessageBox.Discard | QMessageBox.Cancel, QMessageBox.Save)
            if answer == QMessageBox.Cancel:
                return event.ignore()
            if answer == QMessageBox.Save:
                self.save()
                if self.unsaved():   # It could not be written. The window is the only place the changes are.
                    return event.ignore()
        self.trying.runner.stop()
        super().closeEvent(event)
