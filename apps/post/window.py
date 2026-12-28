"""The post-processor editor: folders, the canvas, the source and a place to try it, in one window.

    folders │ canvas          │ what is selected
    names   │                 │ source
            │ try             │

The canvas and the source show the same file. A change on the canvas is written into the source at
once, and what is typed in the source is drawn on the canvas as soon as it can be read.
"""
import inspect
from pathlib import Path

from PySide6.QtCore import QPoint, Qt, QTimer
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import (QFrame, QHBoxLayout, QInputDialog, QLabel, QMenu, QPushButton, QScrollArea, QSplitter,
                               QVBoxLayout, QWidget)

from ...shape.post import prelude
from ...shape.post.folders import GRAPH_FILE, Inside
from ...shape.post.wiring import GATES
from . import theme
from .canvas import Canvas
from .document import Document, Refused
from .files import Files
from .inspector import Inspector
from .library import Library
from .palette import Palette
from .source import Source
from .trying import Trying


class Buffer:
    """A file open in the editor that is not the graph on the canvas: nodes, a prompt, the library."""

    def __init__(self, path, read_only=False):
        self.path, self.read_only = path, read_only
        self.saved = self.text = path.read_text(encoding='utf-8')

    @property
    def unsaved(self):
        return self.text != self.saved

    def save(self):
        if self.read_only:
            raise Refused('This file comes with GRUVE and cannot be changed here.')
        self.path.write_text(self.text, encoding='utf-8')
        self.saved = self.text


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


class Window(QWidget):
    def __init__(self, home):
        super().__init__()
        self.home = home
        self.documents, self.buffers = {}, {}
        self.document = None      # The graph on the canvas.
        self.buffer = None        # The other file in the editor, if it does not show the graph.
        self.view = 'graph'       # What the editor shows: graph, file or compiled.
        self.came_from = []       # The graphs that were entered to get here.
        self.takes = {}           # Graph file -> its last run.
        self.runs = {}            # Graph file -> what the Try list showed for that run.
        self._drawn = None        # The graph file the canvas shows.
        self.said = []            # Everything the window told the user, newest last.
        self._editor_key = None
        self._running = None
        self.palette = None
        self.setWindowTitle('GRUVE  ·  Post-processors')
        self.resize(1680, 1020)
        self._build()
        self._wire()
        self._refresh()

    # Building.

    def _build(self):
        home = self.home
        self.files = Files(home)
        self.library = Library()
        self.canvas = Canvas()
        self.trying = Trying()
        self.inspector = Inspector()
        self.source = Source(self._names)
        self.source.asset_names = self._asset_names

        # The bar.
        self.back = QPushButton('‹  Back')
        self.back.setObjectName('quiet')
        self.back.setToolTip('Back to the graph this one is placed in  (Alt+Left)')
        self.crumb = QLabel()
        self.crumb.setTextFormat(Qt.RichText)
        self.crumb.setFont(theme.font(15))
        self.state = QLabel()
        self.state.setObjectName('muted')
        self.state.setFont(theme.font(12))
        self.copy = QPushButton('Duplicate to edit')
        self.copy.setToolTip('Copy this example into your folder, where it can be changed.')
        self.in_use = QPushButton('Use for dictation')
        self.in_use.setObjectName('inuse')
        self.in_use.setCheckable(True)
        self.in_use.setToolTip('Writes the name of this post-processor into the file in-use of your folder.\n'
                               'This build keeps its own folder: the GRUVE you dictate with is not changed.')
        self.undo_button = QPushButton('Undo')
        self.redo_button = QPushButton('Redo')
        self.save_button = QPushButton('Save')
        for button in (self.undo_button, self.redo_button):
            button.setObjectName('quiet')
        bar = QWidget()
        bar.setObjectName('bar')
        bar.setFixedHeight(50)
        row = QHBoxLayout(bar)
        row.setContentsMargins(14, 0, 12, 0)
        row.setSpacing(8)
        row.addWidget(self.back)
        row.addWidget(self.crumb)
        row.addStretch(1)
        for part in (self.state, self.copy, self.in_use, self.undo_button, self.redo_button, self.save_button):
            row.addWidget(part)

        # The left side: the folders, and the names in reach.
        self.new_button = QPushButton('New')
        self.new_button.setObjectName('quiet')
        new = QMenu(self.new_button)
        new.addAction('Post-processor…', lambda: self.files.new('graph'))
        new.addAction('File of nodes…', lambda: self.files.new('node'))
        new.addAction('Text file…', lambda: self.files.new('text'))
        new.addAction('Folder…', lambda: self.files.new('folder'))
        self.new_button.setMenu(new)
        folders = QWidget()
        folders.setObjectName('side')
        top = QVBoxLayout(folders)
        top.setContentsMargins(10, 8, 8, 6)
        top.setSpacing(4)
        head = QHBoxLayout()
        head.addWidget(_caption('FOLDERS'))
        head.addStretch(1)
        head.addWidget(self.new_button)
        top.addLayout(head)
        top.addWidget(self.files, 1)
        names = QWidget()
        names.setObjectName('side')
        below = QVBoxLayout(names)
        below.setContentsMargins(10, 8, 8, 8)
        below.setSpacing(6)
        below.addWidget(_caption('NAMES IN REACH'))
        below.addWidget(self.library, 1)
        left = QSplitter(Qt.Vertical)
        left.addWidget(folders)
        left.addWidget(names)
        left.setSizes([380, 560])

        # The middle: the canvas, and trying it.
        self.problem = _Banner('problem', self._go_to_problem)
        self.notice = _Banner('notice', lambda: None)
        self.notice.setCursor(Qt.ArrowCursor)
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
        center.setSizes([620, 350])
        self.toast = QLabel(self.canvas)
        self.toast.setFont(theme.font(13))
        self.toast.setWordWrap(True)
        self.toast.hide()
        self._toast_timer = QTimer(self)
        self._toast_timer.setSingleShot(True)
        self._toast_timer.timeout.connect(self.toast.hide)

        # The right side: what is selected, and the source.
        self.file_label = QLabel()
        self.file_label.setTextFormat(Qt.RichText)
        self.file_label.setFont(theme.mono(12))
        self.to_graph = QPushButton()
        self.to_graph.setObjectName('quiet')
        self.one_file = QPushButton('As one file')
        self.one_file.setObjectName('quiet')
        self.one_file.setToolTip('The whole post-processor compiled into one Python file: the files of its nodes one after\n'
                                 'the other, and every graph as one function that returns its tuple.')
        editor = QWidget()
        editor.setObjectName('right')
        under = QVBoxLayout(editor)
        under.setContentsMargins(0, 0, 0, 0)
        under.setSpacing(0)
        head = QHBoxLayout()
        head.setContentsMargins(14, 6, 8, 6)
        head.addWidget(self.file_label, 1)
        head.addWidget(self.to_graph)
        head.addWidget(self.one_file)
        under.addLayout(head)
        under.addWidget(self.source, 1)
        selected = QScrollArea()
        selected.setObjectName('right')
        selected.setWidget(self.inspector)
        selected.setWidgetResizable(True)
        selected.setFrameShape(QFrame.NoFrame)
        selected.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        selected.setStyleSheet(f'QScrollArea#right {{ background:{theme.PANEL}; }}')
        right = QSplitter(Qt.Vertical)
        right.addWidget(selected)
        right.addWidget(editor)
        right.setSizes([400, 550])
        right.setCollapsible(0, False)

        across = QSplitter(Qt.Horizontal)
        for part in (left, center, right):
            across.addWidget(part)
        across.setSizes([240, 920, 520])
        across.setStretchFactor(1, 1)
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
        self.files.changed.connect(self._files_changed)
        self.files.refused.connect(self.say)
        self.library.place_wanted.connect(self._place_from_library)
        self.library.definition_wanted.connect(lambda name, value: self._show_where(defined_at(value), name))
        canvas = self.canvas
        canvas.selected.connect(lambda _: self._show_selection())
        canvas.moved.connect(self._moved)
        canvas.connect_wanted.connect(lambda source, output, target: self._do(
            lambda: self.document.connect(source, output, target)))
        canvas.add_wanted.connect(self._add_wanted)
        canvas.remove_wanted.connect(self._remove)
        canvas.open_wanted.connect(self.show_definition)
        canvas.gate_wanted.connect(self._gate_menu)
        canvas.menu_wanted.connect(self._canvas_menu)
        inspector = self.inspector
        inspector.rename_wanted.connect(self._rename)
        inspector.text_wanted.connect(lambda name, text: self._do(lambda: self.document.set_node_text(name, text))
                                      or self._show_selection())
        inspector.gate_wanted.connect(lambda name, gate: self._do(lambda: self.document.set_gate(name, gate))
                                      or self._show_selection())
        inspector.result_wanted.connect(lambda name: self._do(lambda: self.document.set_result(name)))
        inspector.remove_wanted.connect(self._remove)
        inspector.definition_wanted.connect(self.show_definition)
        inspector.answer_chosen.connect(self._answer)
        self.trying.picked.connect(self.canvas.select_node)
        self.trying.started.connect(self._run_started)
        self.trying.event.connect(self._run_event)
        self.trying.done.connect(self._run_done)
        self.source.edited.connect(self._typed)
        self.source.save_wanted.connect(self.save)
        self.source.undo_wanted.connect(self.undo)
        self.source.redo_wanted.connect(self.redo)
        self._typing.timeout.connect(self._apply_typing)
        self.back.clicked.connect(self.go_back)
        self.copy.clicked.connect(self._duplicate)
        self.in_use.clicked.connect(self._use)
        self.undo_button.clicked.connect(self.undo)
        self.redo_button.clicked.connect(self.redo)
        self.save_button.clicked.connect(self.save)
        self.to_graph.clicked.connect(self._to_graph)
        self.one_file.clicked.connect(self.show_compiled)
        for keys, action in (('F5', self.trying.toggle), ('Ctrl+Return', self.trying.toggle), ('Ctrl+S', self.save),
                             (QKeySequence.Undo, self.undo), (QKeySequence.Redo, self.redo),
                             ('Alt+Left', self.go_back), ('Ctrl+N', lambda: self.files.new('graph'))):
            QShortcut(QKeySequence(keys), self, action)

    # Opening.

    def open(self, path, line=None):
        """Show a file or folder: a graph on the canvas, anything else in the editor."""
        path = Path(path)
        graph = self.home.graph_file(path)
        if graph is not None:
            self.open_graph(graph)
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
        if self.home.graph_file(self.files.current() or self.home.root) != path:
            self.files.select(path)
        if path in self.takes and not self.document.problems:
            self.canvas.show_take(self.takes[path])
        self.trying.show_kept(self.runs.get(path))

    def open_file(self, path, line=None):
        self._flush_typing()
        path = Path(path)
        if path not in self.buffers:
            try:
                locked = self.home.read_only(path)
            except ValueError:
                locked = True   # Not in the folders: a file of GRUVE itself, such as the prelude.
            try:
                self.buffers[path] = Buffer(path, locked)
            except (OSError, ValueError) as error:
                return self.say(f'{path.name} cannot be shown as text: {error}')
        self.buffer, self.view = self.buffers[path], 'file'
        self._show_editor(line)
        self._show_bar()

    def show_definition(self, name):
        """Go to where a placed node is written. A graph inside is opened on the canvas."""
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
            self.open_graph(node.path, entered=True)
            return
        self._show_where(defined_at(node), node.name)

    def _show_where(self, where, name):
        if where is None:
            return self.say(f'{name} is not written in a file that can be shown.')
        path, line = where
        if self.document is not None and path == self.document.path:
            self._to_graph()
            self.source.go_to(line)
        else:
            self.open_file(path, line)

    def go_back(self):
        if self.came_from:
            self.open_graph(self.came_from.pop(), entered=True)

    def _to_graph(self):
        self._flush_typing()
        self.view, self.buffer = 'graph', None
        self._show_editor()
        self._show_bar()

    def show_compiled(self):
        if self.document is None:
            return
        if self.document.unsaved:
            return self.say('Save first. One file is made from what is on disk.')
        try:
            self.compiled = self.home.compile(self.document.path)
        except (ValueError, OSError) as error:
            return self.say(str(error), 'problem')
        self.view, self.buffer = 'compiled', None
        self._show_editor()

    # Showing.

    def _names(self):
        if self.document is not None and self.document.loaded.names:
            names = self.document.loaded.names
        else:
            names = {name: getattr(prelude, name) for name in prelude.__all__}
        return {name: value for name, value in names.items() if not name.startswith('_')}

    def _asset_names(self):
        path = self._editor_path()
        try:
            base = self.home.base(path) if path else None
        except ValueError:
            base = None
        found = []
        if base is not None:
            folder = path.parent.resolve()
            for place in [folder, *folder.parents]:
                found += sorted(entry.name for entry in place.iterdir()
                                if entry.is_file() and entry.suffix in ('.md', '.txt'))
                if place == base:
                    break
        return list(dict.fromkeys(found))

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
            self.canvas.show_graph(document if not broken else None, keep_view and path == self._drawn)
            self._drawn = path
        self.canvas.set_stale(broken)
        self.canvas.hint = ('Choose a post-processor in the folders,\nor make a new one with New.' if document is None
                            else 'The source has a mistake, marked on its line.\nThe canvas waits until it can be read again.'
                            if broken else '')
        self.canvas.viewport().update()
        has_graph = not broken and document is not None
        self.trying.set_graph(document.graph if has_graph else None, document.order() if has_graph else self.trying.order)
        self.library.show_names(self._names())
        self._show_editor()
        self._show_problems()
        self._show_bar()
        self._show_selection()

    def _show_selection(self):
        document = self.document
        if document is None:
            return self.inspector.show_graph(None)
        if document.problems or document.graph is None:
            return self.inspector.show_broken(document)
        take = self.takes.get(document.path)
        nodes, edges = self.canvas.selection()
        if len(nodes) == 1 and not edges:
            self.inspector.show_node(document, nodes[0], take, self.trying.answers)
        elif len(edges) == 1 and not nodes:
            self.inspector.show_edge(document, edges[0], take)
        else:
            self.inspector.show_graph(document, take)

    def _show_editor(self, line=None):
        source, document = self.source, self.document
        if self.view == 'file' and self.buffer is not None:
            key, text, locked = ('file', self.buffer.path), self.buffer.text, self.buffer.read_only
        elif self.view == 'compiled':
            key, text, locked = ('compiled', document.path), self.compiled, True
        elif document is not None:
            self.view = 'graph'
            key, text, locked = ('graph', document.path), document.text, document.read_only
        else:
            key, text, locked = None, '', True
        source.own_undo = key is None or key[0] != 'graph'
        if key != self._editor_key:
            source.show_text(text, locked, line)
            self._editor_key = key
        else:
            source.set_text_keeping_place(text)
            source.setReadOnly(locked)
            if line:
                source.go_to(line)
        shown = key[1] if key and key[0] != 'compiled' else None
        problems = document.problems if document is not None else []
        source.show_problems({problem.line: problem.message for problem in problems
                              if problem.line and shown is not None and Path(problem.path) == shown})
        self._show_file_label()

    def _show_file_label(self):
        document, muted = self.document, theme.MUTED
        if self.view == 'file' and self.buffer is not None:
            try:
                name = self.home.shown(self.buffer.path)
            except ValueError:
                name = f'gruve/{self.buffer.path.parent.name}/{self.buffer.path.name}'
            mark = ('  <span style="color:%s">read only</span>' % theme.FAINT if self.buffer.read_only
                    else '  <span style="color:%s">● not saved</span>' % theme.GOLD if self.buffer.unsaved else '')
        elif self.view == 'compiled':
            name, mark = f'{document.graph.name}.py', f'  <span style="color:{theme.FAINT}">compiled, read only</span>'
        elif document is not None:
            name = self.home.shown(document.path)
            mark = ('  <span style="color:%s">read only</span>' % theme.FAINT if document.read_only
                    else '  <span style="color:%s">● not saved</span>' % theme.GOLD if document.unsaved else '')
        else:
            name, mark = '', ''
        self.file_label.setText(f'<span style="color:{muted}">{name}</span>{mark}')
        self.to_graph.setVisible(document is not None and self.view != 'graph')
        self.to_graph.setText(f'‹  {document.path.name}' if document is not None else '')
        self.one_file.setVisible(document is not None and self.view == 'graph' and document.graph is not None)

    def _show_problems(self):
        document = self.document
        problems = document.problems if document is not None else []
        self.problem.setVisible(bool(problems))
        if problems:
            more = f'    and {len(problems) - 1} more' if len(problems) > 1 else ''
            self.problem.setText(f'{problems[0]}{more}')
            self.problem.setToolTip('\n'.join(map(str, problems)) + '\n\nClick to go there.')
        why = document.loaded.cannot_rewrite if document is not None and not document.read_only else ''
        self.notice.setVisible(bool(why) and not problems)
        self.notice.setText(why)

    def _show_bar(self):
        document = self.document
        self.back.setVisible(bool(self.came_from))
        if document is None:
            self.crumb.setText(f'<span style="color:{theme.MUTED}">Post-processors</span>')
            self.state.setText('')
            for button in (self.copy, self.in_use, self.undo_button, self.redo_button, self.save_button):
                button.setVisible(False)
            return
        *folders, last = self.home.shown(document.path).split('/')
        if last == GRAPH_FILE and folders:
            *folders, name = folders
            last = f'{name}</b> <span style="color:{theme.FAINT}">/ {GRAPH_FILE}</span><b>'
        between = f' <span style="color:{theme.FAINT}">/</span> '
        lead = ''.join(f'<span style="color:{theme.MUTED}">{part}</span>{between}' for part in folders)
        entered = ''.join(f'<span style="color:{theme.FAINT}">{self.home.name_of(path)}  ›  </span>' for path in self.came_from)
        self.crumb.setText(f'{entered}{lead}<b>{last}</b>')
        locked = document.read_only
        used = not locked and self.home.in_use == document.path
        waiting = document.unsaved or (self.buffer is not None and self.buffer.unsaved)
        self.state.setText('An example. It cannot be changed.' if locked else
                           'Typed changes are not saved yet' if waiting else 'Saved')
        self.copy.setVisible(locked)
        self.in_use.setVisible(not locked)
        self.in_use.setChecked(used)
        self.in_use.setText('In use for dictation' if used else 'Use for dictation')
        for button in (self.undo_button, self.redo_button, self.save_button):
            button.setVisible(not locked)
        self.undo_button.setEnabled(bool(document.past))
        self.redo_button.setEnabled(bool(document.future))
        self.save_button.setEnabled(waiting)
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
        if self.view != 'graph' or document is None or document.read_only:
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
        self._flush_typing()
        try:
            if self.view == 'file' and self.buffer is not None:
                self.buffer.save()
                self.home.forget()
                if self.document is not None:   # What was saved may be a node or a prompt the graph uses.
                    self.document.refresh()
                    self._forget_run(self.document.path)
            elif self.document is not None:
                self.document.save()
            else:
                return
        except (Refused, OSError) as error:
            return self.say(str(error), 'problem')
        self.files.refresh()
        self._refresh()

    def undo(self):
        self._step(lambda document: document.undo())

    def redo(self):
        self._step(lambda document: document.redo())

    def _step(self, step):
        self._flush_typing()
        if self.document is not None and not self.document.read_only and step(self.document):
            self._forget_run(self.document.path)
            if self.view != 'graph':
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
        if self.view == 'compiled':
            self.view = 'graph'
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

    def _add_wanted(self, where, source, output):
        if not self._may_change():
            return
        fed = (source + (f'.{output}' if output else '')) if source else None
        self.palette = Palette(self._names(), self, fed)
        self.palette.chosen.connect(lambda text: self.add(text, where, source, output))
        spot = self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(where))
        theme.place_on_screen(self.palette, spot.x(), spot.y() - 20)
        self.palette.show()
        self.palette.find.setFocus()

    def add(self, text, where, source=None, output=None):
        """Place a node written as `text` with its left side at the scene point `where`."""
        made = []
        place = (round(where.x() / 10) * 10, round(where.y() / 10) * 10 - 30)
        if self._do(lambda: made.append(self.document.add(text, place, source, output))):
            self.canvas.select_node(made[0])
            self.canvas.setFocus()
            return made[0]
        return None

    def _place_from_library(self, name):
        if not self._may_change():
            return
        nodes, _ = self.canvas.selection()
        if len(nodes) == 1:   # Wire it from what is selected, like pressing A there.
            self.canvas.add_wanted.disconnect(self._add_wanted)
            self.canvas.add_wanted.connect(once := lambda where, source, output: self.add(name, where, source, output))
            self.canvas.add_after_selection()
            self.canvas.add_wanted.disconnect(once)
            self.canvas.add_wanted.connect(self._add_wanted)
        else:
            self.add(name, self.canvas.mapToScene(self.canvas.viewport().rect().center()))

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
        else:
            self._show_selection()

    def _ask_name(self, name):
        new, ok = QInputDialog.getText(self, 'Rename', 'The name what this node gives is bound to:', text=name)
        if ok and new.strip():
            self._rename(name, new.strip())

    def _gate_menu(self, name, where):
        if not self._may_change():
            return
        menu = QMenu(self)
        menu.setFont(theme.mono(12))
        chosen = self.document.spec(name).gate
        for gate, about in GATES.items():
            action = menu.addAction(f'{gate:<7} {about}')
            action.setCheckable(True)
            action.setChecked(gate == chosen)
            action.triggered.connect(lambda _=False, g=gate: self._do(lambda: self.document.set_gate(name, g)))
        menu.popup(where)
        self.menu = menu

    def _canvas_menu(self, what, where):
        if self.document is None or self.document.graph is None:
            return
        menu = QMenu(self)
        kind, key = what
        if kind == 'node' and key != 'heard':
            placed = self.document.placed(key)
            inside = placed is not None and placed.node.kind == 'graph'
            menu.addAction('Open the graph' if inside else 'Go to its definition', lambda: self.show_definition(key))
            menu.addAction('Add a node after it…', self.canvas.add_after_selection)
            menu.addSeparator()
            menu.addAction('Rename…', lambda: self._ask_name(key))
            give = menu.addAction('Give this as the result of the graph', lambda: self._do(lambda: self.document.set_result(key)))
            give.setEnabled(self.document.result != key)
            gates = menu.addMenu('When envelopes arrive')
            gates.setFont(theme.mono(12))
            for gate, about in GATES.items():
                action = gates.addAction(f'{gate:<7} {about}')
                action.setCheckable(True)
                action.setChecked(gate == self.document.spec(key).gate)
                action.triggered.connect(lambda _=False, g=gate: self._do(lambda: self.document.set_gate(key, g)))
            menu.addSeparator()
            menu.addAction('Delete', lambda: self._remove([key], []))
        elif kind == 'node':
            menu.addAction('Add a node fed by heard…', self.canvas.add_after_selection)
        elif kind == 'edge':
            menu.addAction('Delete this edge', lambda: self._remove([], [key]))
        else:
            menu.addAction('Add a node here…', lambda: self._add_wanted(key, None, None))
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

    def _run_event(self, event):
        if self.document is not None and self.document.path == self._running and not event.path:
            self.canvas.show_event(event)

    def _run_done(self, take):
        if self._running is not None:
            self.takes[self._running] = take
            self.runs[self._running] = self.trying.kept()
        if self.document is not None and self.document.path == self._running:
            self._show_selection()
        self._running = None

    # The folders.

    def _files_changed(self, show):
        self.home.forget()
        for held in (self.documents, self.buffers):
            for path in [path for path in held if not path.is_file()]:
                del held[path]
        if self.document is not None and not self.document.path.is_file():
            self.document, self.view = None, 'graph'
            self.came_from.clear()
        if self.buffer is not None and not self.buffer.path.is_file():
            self.buffer, self.view = None, 'graph'
        self.came_from = [path for path in self.came_from if path.is_file()]
        self.files.refresh(select=show)
        if self.document is not None:
            self.document.refresh()
        self._refresh()
        if show is not None:
            self.open(show)

    def _duplicate(self):
        if self.document is None:
            return
        path = self.document.path
        try:
            made = self.home.duplicate(path.parent if path.name == GRAPH_FILE else path)
        except OSError as error:
            return self.say(str(error), 'problem')
        self._files_changed(made)
        self.say(f'{self.home.shown(made)} is yours now. Change it as you like.')

    def _use(self):
        document = self.document
        if document is None or document.read_only:
            return
        self.home.use(None if self.home.in_use == document.path else document.path)
        self.files.refresh()
        self._show_bar()

    def closeEvent(self, event):
        self.trying.runner.stop()
        super().closeEvent(event)
