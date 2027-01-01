"""The visual editor: one graph at a time, a sidebar for what is selected, and a way into every node.

Nothing here needs code. Nodes come from the list on the left, from the menu on the canvas, or from a
wire that is dropped on empty space. A double click goes inside a node of your own, and the names above
the canvas lead back out. What was built can be saved as a node and used in the next one.
"""
from __future__ import annotations

import asyncio
from dataclasses import dataclass, field, replace
from threading import Thread

from PySide6.QtCore import QPoint, QPointF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QFrame, QHBoxLayout, QLineEdit, QSizePolicy, QSplitter, QStackedWidget, QTextBrowser, QWidget

from ...nodes import mine, presets, store
from ...nodes.code import load
from ...nodes.compiler import compiled
from ...nodes.graph import BACK, INTO, Graph, Link, Result, accepts, check_name, resolve
from ...nodes.spec import INPUT, MISSING, NodeProblem, Port, Spec
from . import graph_menus
from .generator import Generator, instructions
from .graph_menus import Item
from .theme import GLYPHS, GOLD, INK, MINT, MUTED, RED, VIOLET, Button, Elided, box, font, label, line
from .visual_canvas import Canvas, Preview, about_spec, arrange, brief, colored, words
from .visual_find import Finder, Palette
from .prompt_box import PromptBox
from .visual_properties import Long, Properties

RETURN = Spec("return", "Return", "Output", "What you wire in here comes out of this node when you use it in another graph.",
              inputs=(Port("result", "Any"),))
STYLE = """
QFrame#work {background:#131922; border:1px solid #303e51; border-radius:10px;}
QFrame#ask {background:#17202c; border:1px solid #82e6c1; border-radius:10px;}
QTextBrowser#code {background:#10161f; border:0; border-top:1px solid #303e51; padding:10px;}
QPushButton#saved:disabled {color:#77859a; background:#1c2431; border-color:#2b3442;}
QPushButton#crumb {background:transparent; border-color:transparent; padding:3px 7px; color:#b8caff;}
QPushButton#crumb:hover {background:#22303f;}
"""


@dataclass
class Level:
    """One graph that is open, with the way back through its changes."""
    doc: store.Document
    undo: list = field(default_factory=list)
    redo: list = field(default_factory=list)
    memory: dict = field(default_factory=dict)  # Values of properties that are inputs now, for switching back.
    selection: list = field(default_factory=list)
    view: object = None
    key: object = None           # What the last change was about, so that typing is one step back and not twenty.
    moved: bool = False
    box: str = ""                # The node it was entered through.
    readonly: bool = False       # A built-in node. It can be looked at, and copied.
    place: object = None         # Where to put it in the graph before this one, once it is saved.
    disk: object = None          # The graph as it was last read from the file.

    def __post_init__(self):
        self.disk = self.doc.graph


@dataclass
class Drafting:
    """A request that is being carried out on one graph."""
    level: Level
    generator: Generator
    choice: object
    key: tuple
    retries: int = 0
    error: str = ""              # Why the last version of the file could not be drawn.


class Ask(QFrame):
    """One question with one field, over the canvas."""

    def __init__(self, parent):
        super().__init__(parent)
        self.setObjectName("ask")
        column = box(self, vertical=True, gap=8, margin=13)
        self.title = label("", 14, INK, 650)
        self.note = label("", 12, MUTED, wrap=True)
        self.field = QLineEdit()
        self.field.setFont(font(14))
        self.go = Button("", self.submit, "primary")
        self.go.setFont(font(13, 600))
        self.stop = Button("Cancel", self.hide)
        self.stop.setFont(font(13, 500))
        for widget in (self.title, self.note, self.field):
            column.addWidget(widget)
        column.addLayout(line(None, self.stop, self.go))
        self.field.returnPressed.connect(self.submit)
        self.setFixedWidth(400)
        self.then = None
        self.hide()

    def open(self, title, note, action, then, text=""):
        self.title.setText(title)
        self.told = note
        self.note.setText(note)
        self.note.setStyleSheet(f"background:transparent; color:{MUTED}")
        self.go.setText(action)
        self.field.setAccessibleName(title)
        self.field.setText(text)
        self.then = then
        self.adjustSize()
        self.setFixedHeight(self.layout().heightForWidth(self.width()))
        self.move((self.parentWidget().width() - self.width()) // 2, 70)
        self.show()
        self.raise_()
        self.field.setFocus()
        self.field.selectAll()

    def submit(self):
        try:
            self.then(self.field.text().strip())
        except (NodeProblem, OSError, ValueError) as error:
            self.note.setText(str(error))
            self.note.setStyleSheet(f"background:transparent; color:{RED}")
            self.setFixedHeight(self.layout().heightForWidth(self.width()))
        else:
            self.hide()

    def keyPressEvent(self, event):
        if event.key() == Qt.Key_Escape:
            self.hide()
            self.parentWidget().canvas.setFocus()
        else:
            super().keyPressEvent(event)


class Sheet(QWidget):
    """A text file that a node reads, such as a prompt, to write without leaving the graph."""

    def __init__(self, editor):
        super().__init__()
        self.editor, self.path, self.was = editor, None, ""
        column = box(self, vertical=True, gap=10, margin=(20, 16, 20, 16))
        self.title = label("", 16, INK, 700)
        self.close_ = Button("Back to the graph", lambda: self.leave())
        self.write = Button("Save file", self.save, "primary")
        for button in (self.close_, self.write):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        column.addLayout(line((self.title, 1), self.close_, self.write))
        self.text = Long(most=16777215)
        self.text.setAccessibleName("Text of the file")
        self.text.grow = lambda: None
        self.text.setMinimumHeight(0)
        self.text.setMaximumHeight(16777215)
        self.text.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        column.addWidget(self.text, 1)

    def open(self, path):
        self.was = path.read_text(encoding="utf-8") if path.exists() else ""  # First, because it may not be text.
        self.path = path
        self.title.setText(path.name)
        self.text.setPlainText(self.was)
        self.editor.board.pages.setCurrentWidget(self)
        self.text.setFocus()

    @property
    def dirty(self):
        return self.path is not None and self.text.toPlainText() != self.was

    def keep(self, always=False):
        """Write what was typed. This comes before anything that shows another page, so no text is ever lost."""
        if not always and not self.dirty:
            return
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            mine.put(self.path, self.text.toPlainText())
        except OSError as error:
            raise NodeProblem(f"{self.path.name} could not be saved: {error.strerror or error}.") from None
        self.was = self.text.toPlainText()

    def save(self):
        self.leave(always=True)
        if not self.dirty:
            self.editor.refresh()
            self.editor.say(f"{self.path.name} saved.")

    def leave(self, always=False):
        """Go back to the graph. False when the text could not be written, and then it stays here."""
        try:
            self.keep(always)
        except NodeProblem as error:
            self.editor.say(str(error), RED)
            return False
        self.editor.back_to_graph()
        return True


class Board(QFrame):
    """The canvas with what floats over it."""

    def __init__(self, editor):
        super().__init__()
        self.setObjectName("work")
        self.pages = QStackedWidget()
        self.canvas = Canvas()
        self.pages.addWidget(self.canvas)
        self.source = QTextBrowser()
        self.source.setObjectName("code")
        self.source.setFont(font(13))
        self.source.setOpenLinks(False)
        self.source.anchorClicked.connect(lambda _: editor.back_to_graph())
        self.pages.addWidget(self.source)
        self.sheet = Sheet(editor)
        self.pages.addWidget(self.sheet)
        self.code = QTextBrowser()
        self.code.setObjectName("code")
        self.code.setFont(font(12))
        self.code.setAccessibleName("The graph as Coconut")
        self.code.hide()
        self.split = QSplitter(Qt.Vertical)
        self.split.setChildrenCollapsible(False)
        self.split.addWidget(self.pages)
        self.split.addWidget(self.code)
        self.split.setStretchFactor(0, 3)
        self.split.setStretchFactor(1, 2)
        self.column = box(self, vertical=True, gap=0, margin=1)
        self.column.addWidget(self.split, 1)
        self.message = label("", 13, INK, 500)
        self.message.setParent(self)
        self.message.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.message.hide()
        self.expire = QTimer(self, singleShot=True, interval=7000)
        self.expire.timeout.connect(self.message.hide)
        self.finder, self.ask = Finder(self), Ask(self)

    def say(self, text, color=INK):
        self.message.setText(text)
        self.message.setVisible(bool(text))
        if text:
            self.message.setWordWrap(True)
            self.message.setStyleSheet(f"background:#17202c; color:{color}; border:1px solid {color}; border-radius:8px; padding:8px 12px")
            self.message.setFixedWidth(min(self.width() - 40, max(180, self.message.fontMetrics().horizontalAdvance(text) + 34)))
            self.message.setFixedHeight(self.message.heightForWidth(self.message.width()))
            self.message.move(16, 14)
            self.message.raise_()
            self.expire.start()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        if self.ask.isVisible():
            self.ask.move((self.width() - self.ask.width()) // 2, 70)


class VisualEditor(QWidget):
    saved = Signal(object)       # The document that was written.
    applied = Signal(object)     # Use this post-processor for dictation.
    changed = Signal()           # Something is unsaved now, or is not any more.
    reveal = Signal()            # Something was clicked, and its properties should be in view.
    ran = Signal(object, object)

    def __init__(self, presets_folder, *, embedded=False):
        super().__init__()
        self.root = presets_folder
        mine.use(presets_folder.parent / "nodes")
        self.setStyleSheet(STYLE)
        self.levels, self.at = [], -1
        self.kept = {}        # Every graph that was opened and has unsaved changes, by path.
        self.typing = None
        self.turn = 0
        self.stamp = None  # Which file was last looked at, and when it had been written.
        self.disk = QTimer(self, interval=700)
        self.disk.timeout.connect(self.watch_file)
        self.disk.start()
        self.events, self.cut, self.running = [], (), None
        self.clipboard = None
        self.fits = {}
        self.board = Board(self)
        self.canvas, self.finder, self.ask = self.board.canvas, self.board.finder, self.board.ask
        self.palette_list = Palette()
        self.properties = Properties(self)
        self.drafting = None  # What a running request is changing.
        self.generators = {}  # One NeoPi session for each graph, so that the next request follows on.
        self.prompt_box = PromptBox(presets_folder.parent / "generate.json", self.generate, self.stop_generating)
        self.card = Preview(self)

        outer = box(self, vertical=True, gap=7)
        self.crumbs = QHBoxLayout()
        self.crumbs.setSpacing(0)
        self.dot = label("", 12, GOLD, 500)
        self.back_step = Button("↶", self.step_back, name="Undo")
        self.forward_step = Button("↷", self.step_forward, name="Redo")
        self.back_step.setToolTip("Undo   Ctrl+Z")
        self.forward_step.setToolTip("Redo   Ctrl+Shift+Z")
        for button in (self.back_step, self.forward_step):
            button.setFixedSize(34, 30)
            button.setStyleSheet("padding:0")
        self.show_code = Button("Code", self.toggle_code, name="Show the code")
        self.show_code.setToolTip("Read the graph as Coconut. It is written for you.")
        self.show_code.setCheckable(True)
        self.save_button = Button("Saved", self.save, "saved", name="Save")
        self.use_button = Button("Use for dictation", lambda: self.applied.emit(self.levels[0].doc), "primary")
        for button, width in ((self.show_code, 66), (self.save_button, 84), (self.use_button, 159)):
            button.setFont(font(13, 600))
            button.setFixedSize(width, 30)
        self.top = QWidget()
        self.top.setFixedHeight(38)
        row = line(gap=8)
        row.addLayout(self.crumbs)
        row.addWidget(self.dot)
        row.addStretch(1)
        for button in (self.back_step, self.forward_step, self.show_code, self.save_button, self.use_button):
            row.addWidget(button)
        row.setContentsMargins(2, 0, 0, 0)
        self.top.setLayout(row)
        outer.addWidget(self.top)
        self.columns = QSplitter(Qt.Horizontal)
        self.columns.setHandleWidth(9)
        self.columns.setChildrenCollapsible(False)
        if not embedded:
            self.columns.addWidget(self.palette_list)
            self.palette_list.setMinimumWidth(220)
        self.columns.addWidget(self.board)
        self.columns.addWidget(self.properties)
        self.columns.setStretchFactor(self.columns.indexOf(self.board), 1)
        self.columns.setSizes([800, 420] if embedded else [230, 820, 420])
        outer.addWidget(self.columns, 1)
        self.build_try()

        self.ghost = label("", 13, INK, 600)
        self.ghost.setParent(self)
        self.ghost.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.ghost.hide()
        canvas, palette = self.canvas, self.palette_list
        canvas.picked.connect(self.picked)
        canvas.touched.connect(self.reveal)
        canvas.moved.connect(self.moved)
        canvas.connected.connect(self.connected)
        canvas.rewired.connect(self.rewired)
        canvas.wished.connect(self.wished)
        canvas.asked.connect(self.menu)
        canvas.entered.connect(self.enter)
        canvas.adding.connect(self.find_here)
        canvas.pressed_key.connect(self.pressed)
        canvas.said.connect(self.say)
        palette.chosen.connect(lambda kind: self.add(kind))
        palette.dragged.connect(self.carry)
        palette.dropped.connect(self.put_down)
        palette.fresh.connect(lambda: self.new_node())
        palette.asked.connect(self.palette_menu)
        palette.about.connect(self.show_card)
        self.finder.chosen.connect(self.found)
        self.ran.connect(self.finished)
        self.aim = None
        keys = [("Ctrl+Z", self.step_back), ("Ctrl+Shift+Z", self.step_forward), ("Ctrl+Y", self.step_forward), ("Alt+Left", self.leave)]
        if not embedded:  # Studio has these keys for every page.
            keys += [("Ctrl+S", self.save), ("Ctrl+Return", self.run), ("F5", self.run)]
        for key, act in keys:
            shortcut = QShortcut(QKeySequence(key), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(act)

    # The graph that is shown -----------------------------------------------------------------

    @property
    def level(self):
        return self.levels[self.at]

    @property
    def doc(self):
        return self.level.doc

    @property
    def graph(self):
        return self.doc.graph

    @property
    def specs(self):
        return self.doc.specs

    @property
    def selection(self):
        return self.level.selection

    def open(self, path):
        """Show a post-processor or a node of your own, on its own."""
        path = path / store.ENTRY if path.is_dir() else path
        self.board.sheet.keep()
        level = self.kept.get(path) or Level(store.open_graph(path))
        self.show_levels([level])

    def show_document(self, doc):
        self.show_levels([Level(doc)])

    def show_levels(self, levels):
        if self.levels and self.at >= 0:
            self.remember_view()
        self.levels, self.at = levels, len(levels) - 1
        self.kept[self.doc.path] = self.level
        self.specs_again()
        self.show_level()

    def show_level(self):
        level = self.level
        self.board.pages.setCurrentIndex(0)
        self.properties.setEnabled(True)
        self.place_new(self.doc)
        self.refresh()
        if level.view is None:
            self.canvas.fit()
            QTimer.singleShot(0, self, lambda: self.levels and self.level is level and level.view is None and self.canvas.fit())
        else:
            self.canvas.setTransform(level.view[0])
            self.canvas.centerOn(level.view[1])
        self.canvas.setFocus()

    @staticmethod
    def boxes_of(graph):
        return [INTO, *graph.names, *([BACK] if graph.results is not None else [])]

    def remember_view(self):
        self.level.view = self.canvas.transform(), self.canvas.mapToScene(self.canvas.viewport().rect().center())

    def refresh(self, focus=None):
        """Draw everything again from the graph."""
        level = self.level
        self.typing = resolve(self.graph, self.specs)
        names = {*self.boxes_of(self.graph)}
        sockets = {(target, key) for target in names for key in [s.key for s in self.sockets(target)]}
        level.selection = [item for item in level.selection if item in names or item in sockets]
        self.canvas.display(self.graph, self.specs, self.typing, self.doc.places, level.selection)
        self.show_run()
        self.properties.display(focus=focus)
        self.header()
        if self.board.code.isVisible():
            self.write_code()

    def sockets(self, name):
        return self.graph.sockets(name, self.specs) if name in (INTO, BACK) or self.graph.names[name].type in self.specs else ()

    def dirty(self, level=None):
        doc = (level or self.level).doc
        try:
            return store.source(doc) != doc.text
        except NodeProblem:
            return True

    def unsaved(self):
        """The names of every graph with changes that were not saved."""
        graphs = [level.doc.title for level in {id(v): v for v in (*self.kept.values(), *self.levels)}.values() if self.dirty(level)]
        return [*graphs, self.board.sheet.path.name] if self.board.sheet.dirty else graphs

    def header(self):
        while self.crumbs.count():
            if widget := self.crumbs.takeAt(0).widget():
                widget.hide()
                widget.deleteLater()
        for index, level in enumerate(self.levels):
            last = index == self.at
            if index:
                self.crumbs.addWidget(label(" › ", 15, MUTED))
            if last:
                icon = label(GLYPHS["graph"] + "  ", 15, VIOLET)
                name = Elided(level.doc.title, 16, INK, 700)
                name.setSizePolicy(QSizePolicy.Maximum, QSizePolicy.Preferred)
                self.crumbs.addWidget(icon)
                self.crumbs.addWidget(name)
            else:
                button = Button(level.doc.title, lambda index=index: self.leave(index), "crumb", name=f"Back to {level.doc.title}")
                button.setFont(font(15, 600))
                self.crumbs.addWidget(button)
        dirty, fixed = self.dirty(), self.level.readonly
        self.dot.setText("unsaved" if dirty else "built in" if fixed else "")
        self.save_button.setText("Make it your own" if fixed else "Save" if dirty else "Saved")
        self.save_button.setFixedWidth(150 if fixed else 84)
        self.save_button.setAccessibleName("Make it your own" if fixed else "Save")
        self.save_button.setObjectName("" if dirty or fixed else "saved")
        self.save_button.style().unpolish(self.save_button)
        self.save_button.style().polish(self.save_button)
        self.save_button.setEnabled(dirty or fixed)
        self.use_button.setVisible(self.doc.entry)
        self.back_step.setEnabled(bool(self.level.undo))
        self.forward_step.setEnabled(bool(self.level.redo))
        self.try_row.setVisible(True)
        self.changed.emit()

    def show_use(self, active):
        """Whether dictation uses this post-processor already."""
        self.active = active
        ready = active and not self.dirty()
        self.use_button.setText("In use" if ready else "Save and use" if self.dirty() else "Use for dictation")
        self.use_button.setEnabled(not ready)

    def say(self, text, color=MINT):
        self.board.say(text, color)

    # The file on disk ------------------------------------------------------------------------

    def watch_file(self):
        """Draw the graph again when something else writes its file. Unsaved changes are never replaced."""
        if not (self.levels and self.isVisible()) or self.drafting or self.level.readonly:
            return
        doc = self.doc
        try:
            stamp = doc.path, doc.path.stat().st_mtime_ns
            if stamp == self.stamp:
                return
            text = doc.path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            return
        self.stamp = stamp
        if text == doc.text:
            return
        # A hand-written file counts as unsaved as soon as it is read, so the graph itself is compared too.
        if self.dirty() and doc.graph != self.level.disk:
            self.say(f"{doc.path.name} changed on disk. Your unsaved changes are kept; saving replaces the file.", GOLD)
            return
        try:
            fresh = store.open_graph(doc.path)
        except Exception as error:  # Half written, or not only nodes and wires.
            self.say(f"{doc.path.name} changed and cannot be drawn: {error}", GOLD)
            return
        level = self.level
        level.undo.append((doc.graph, dict(doc.places), list(level.selection)))
        level.redo.clear()
        level.key = None
        doc.graph, doc.specs, doc.text = fresh.graph, fresh.specs, fresh.text
        level.disk = fresh.graph
        self.place_new(doc)
        self.refresh()

    def place_new(self, doc):
        """Find room for nodes that have none. With many new ones, everything is arranged again."""
        names = self.boxes_of(doc.graph)
        if not (missing := [name for name in names if name not in doc.places]):
            return False
        spots = arrange(doc.graph, doc.specs)
        kept = [doc.places[name] for name in names if name not in missing]
        # A new node that would lie on another one: then everything is arranged again.
        crowded = any(abs(spots[new][0] - x) < 230 and abs(spots[new][1] - y) < 120 for new in missing for x, y in kept)
        doc.places = spots if crowded or len(missing) > 2 or not kept else doc.places | {n: spots[n] for n in missing}
        return True

    # Generating ------------------------------------------------------------------------------

    def generate(self, request, choice):
        """Have NeoPi change this graph. What it writes appears here as an ordinary change, not yet saved."""
        if self.drafting:
            return
        level = self.level
        if level.readonly:
            self.prompt_box.say("This node is built in. Make it your own to change it.", True)
            return
        try:
            path = level.doc.path
            generator = self.generators.get(path)
            if generator is None:
                generator = self.generators[path] = Generator(self, path, instructions(path.name, level.doc.specs))
                generator.said.connect(self.prompt_box.say)
                generator.drafted.connect(self.take_draft)
                generator.done.connect(self.generated)
            generator.write(store.source(level.doc))
            self.turn += 1
            self.drafting = Drafting(level, generator, choice, ("generate", self.turn))
            self.prompt_box.busy(True)
            generator.ask(request, choice)
        except (NodeProblem, OSError, RuntimeError) as error:
            self.drafting = None
            self.prompt_box.busy(False)
            self.prompt_box.say(str(error), True)

    def stop_generating(self):
        if self.drafting:
            self.drafting.generator.abort()

    def take_draft(self, text):
        """The graph file was changed. Draw it, unless it is only half written."""
        if not (drafting := self.drafting):
            return
        level, doc = drafting.level, drafting.level.doc
        try:
            python = compiled(text, doc.path.name, entry=doc.entry)
            flow = load(python, doc.path)
        except Exception as error:  # A model wrote it. Anything can be wrong with it.
            drafting.error = str(error) or type(error).__name__
            return
        drafting.error = ""
        if flow.graph == doc.graph:
            return
        if level.key != drafting.key:  # One request is one step back.
            level.undo.append((doc.graph, dict(doc.places), list(level.selection)))
            del level.undo[:-200]
            level.key = drafting.key
        level.redo.clear()
        doc.specs = doc.specs | flow.specs
        doc.graph = flow.graph
        added = self.place_new(doc)
        level.selection = [item for item in level.selection if item in self.boxes_of(doc.graph)]
        if self.levels and self.level is level:
            self.refresh()
            if added:
                self.canvas.fit()

    def generated(self, status, message):
        if not (drafting := self.drafting):
            return
        if status == "completed" and drafting.error and drafting.retries < 2:
            drafting.retries += 1
            problem, drafting.error = drafting.error, ""
            drafting.generator.ask(f"The canvas cannot draw the file: {problem}\nFix it.", drafting.choice)
            return
        self.drafting = None
        self.prompt_box.busy(False)
        if status == "error":
            self.prompt_box.say(message, True)
        elif drafting.error:
            self.prompt_box.say(f"The last version could not be drawn: {drafting.error}", True)
        elif status == "aborted":
            self.prompt_box.say("Stopped.")
        else:
            self.prompt_box.say(message or "Done.")
            self.prompt_box.sent()

    def close_generators(self):
        self.drafting = None
        for generator in self.generators.values():
            generator.close()
        self.generators = {}

    # Changing --------------------------------------------------------------------------------

    def alter(self, graph, *, key=None, select=None, focus=None):
        """Take a new graph as the present one, and keep the old one for undo."""
        level = self.level
        if level.readonly:
            self.say("This node is built in. Make it your own to change it.", GOLD)
            self.properties.shape_shown = None
            QTimer.singleShot(0, self, self.refresh)  # What was typed or ticked goes back.
            return
        if graph == self.graph and set(self.boxes_of(graph)) <= set(self.doc.places):
            return
        if key is None or key != level.key:
            level.undo.append((self.graph, dict(self.doc.places), list(level.selection)))
            del level.undo[:-200]
        level.key = key
        level.redo.clear()
        self.doc.graph = graph
        if select is not None:
            level.selection = select
        self.refresh(focus)

    def travel(self, one, other):
        level = self.level
        if one:
            other.append((self.graph, dict(self.doc.places), list(level.selection)))
            self.doc.graph, self.doc.places, level.selection = one.pop()
            level.key = None
            self.refresh()

    def step_back(self):
        self.travel(self.level.undo, self.level.redo)

    def step_forward(self):
        self.travel(self.level.redo, self.level.undo)

    def picked(self):
        self.level.selection = self.canvas.selected()
        self.level.key = None
        self.properties.display()

    def moved(self, places):
        self.level.undo.append((self.graph, dict(self.doc.places), list(self.selection)))
        self.level.redo.clear()
        self.doc.places.update(places)
        self.level.moved = True
        self.back_step.setEnabled(True)

    def connected(self, link, target, key):
        if target == BACK and key == "+":
            self.add_output(link)
            return
        try:
            self.alter(self.graph.connect(link, target, key, self.specs))
        except NodeProblem as error:
            self.say(str(error), RED)

    def rewired(self, pulled, to):
        graph = self.graph.connect(None, *pulled, self.specs)
        link, target, key = to
        if target == BACK and key == "+":
            self.doc.graph, before = graph, self.graph
            self.add_output(link)
            self.level.undo[-1] = (before, *self.level.undo[-1][1:])
            return
        self.alter(graph.connect(link, target, key, self.specs))

    def add_output(self, link=None):
        """Another output of this node. The first wire takes the one that is there already."""
        results = list(self.graph.results or ())
        empty = next((i for i, r in enumerate(results) if r.link is None), None)
        if link is not None and empty is not None:
            results[empty] = replace(results[empty], link=link)
        else:
            base = link.port if link is not None and link.port not in ("value",) else "result"
            taken, name, index = {r.name for r in results}, base, 2
            while name in taken:
                name, index = f"{base}_{index}", index + 1
            results.append(Result(name, link))
        self.alter(self.graph.set_results(results), select=[BACK])

    def rename(self, name, new):
        try:
            graph = self.graph.rename(name, new, taken=self.specs)
        except NodeProblem as error:
            self.say(str(error), RED)
            self.properties.shape_shown = None
            self.properties.display()
            return
        self.doc.places[new] = self.doc.places.get(name, (0, 0))
        self.alter(graph, select=[new])

    def switch(self, name, key, to_input):
        """A property is a value or an input. Its value is kept in mind for the way back."""
        level, node = self.level, self.graph.names[name]
        if to_input:
            if key in node.values:
                level.memory[name, key] = node.values[key]
            self.alter(self.graph.set(name, key, INPUT, self.specs))
            self.say(f"{key} has a socket now. Wire something into it.")
        else:
            self.alter(self.graph.set(name, key, level.memory.pop((name, key), MISSING), self.specs))

    def remove(self):
        names = [item for item in self.selection if isinstance(item, str) and item != INTO]
        graph = self.graph
        for item in self.selection:
            if isinstance(item, tuple) and item[0] not in names:
                graph = graph.connect(None, *item, self.specs)
        if INTO in self.selection and not names:
            self.say("The input stays. Everything starts there.", MUTED)
        if names or graph != self.graph:
            self.alter(graph.remove(*names), select=[])

    def duplicate(self):
        names = [n for n in self.selection if isinstance(n, str) and n in self.graph.names]
        if names:
            graph, fresh = self.graph.copy(names)
            for old, new in zip(names, fresh):
                x, y = self.doc.places[old]
                self.doc.places[new] = (x + 36, y + 48)
            self.alter(graph, select=list(fresh))

    def copy(self):
        names = [n for n in self.selection if isinstance(n, str) and n in self.graph.names]
        if names:
            self.clipboard = [(self.graph.names[n], self.specs[self.graph.names[n].type], self.doc.places[n]) for n in names]
            self.say(f"Copied {len(names)} node{'s' * (len(names) != 1)}.")

    def paste(self):
        """Put the copied nodes into this graph. Wires among them come along."""
        if not self.clipboard:
            return
        graph, fresh = self.graph, {}
        for node, spec, _ in self.clipboard:
            if not self.allowed(spec):
                return
            graph, fresh[node.name] = graph.add(spec, name=node.name.rstrip("0123456789").rstrip("_") or node.name)
        swap = lambda link: Link(fresh[link.box], link.port) if link and link.box in fresh else None
        for node, _, (x, y) in self.clipboard:
            new = fresh[node.name]
            graph = graph.with_box(replace(node, name=new, wires=tuple(map(swap, node.wires)), dynamic={k: swap(v) for k, v in node.dynamic.items()}))
            self.doc.places[new] = (x + 40, y + 40)
        self.alter(graph, select=list(fresh.values()))

    # Adding ----------------------------------------------------------------------------------

    def allowed(self, spec):
        """A node cannot be put inside itself, also not through another one."""
        name = self.graph.name
        if not self.doc.entry and (spec.id == name or spec.flow is not None and name in mine.uses(spec.flow)):
            self.say(f"{spec.title} contains {name}, so it cannot go inside it." if spec.id != name else "A node cannot contain itself.", RED)
            return False
        return True

    def add(self, kind, point=None, link=None, sink=None):
        """Put a node on the canvas, wired to where the wire came from if there was one."""
        if kind == "return":
            place = point or self.free_spot((180, 90))
            if self.graph.results is None:
                self.doc.places[BACK] = (place.x(), place.y())
                self.alter(self.graph.set_results([Result(link.port if link and link.port != "value" else "result", link)]), select=[BACK])
            else:
                self.add_output(link)
            return
        spec = self.specs.get(kind)
        if spec is None or not self.allowed(spec):
            return
        # What decides the result is written down from the start, also when it is the usual value.
        firm = {f.name: f.default for f in spec.fields if (f.kind in ("model", "file") or f.name == "provider") and f.default not in (MISSING, None)}
        graph, name = self.graph.add(spec, values=firm)
        if link or sink:
            key = self.fits.get(kind)
            graph = graph.connect(link, name, key, self.specs) if link else graph.connect(Link(name, key), *sink, self.specs)
        self.doc.places[name] = (0, 0)
        spot = point or self.free_spot((230, 110))
        self.doc.places[name] = (spot.x(), spot.y())
        self.alter(graph, select=[name])

    def free_spot(self, size):
        """To the right of what is selected, else in the middle of the view, and not on top of a node."""
        view = self.canvas
        chosen = [n for n in self.selection if isinstance(n, str) and n in view.items_by]
        if chosen:
            item = view.items_by[chosen[-1]]
            spot = item.pos() + QPointF(item.width + 70, 0)
        else:
            spot = view.mapToScene(view.viewport().rect().center()) - QPointF(size[0] / 2, size[1] / 2)
        while any(QRectF(spot.x() - 16, spot.y() - 24, size[0] + 32, size[1] + 40).intersects(
                QRectF(item.pos().x(), item.pos().y(), item.width, item.height)) for item in view.items_by.values()):
            spot += QPointF(0, 40)
        return spot

    def offered(self):
        """The kinds that can be added here, with Return for a node of your own."""
        return [*(spec for spec in self.specs.values() if not spec.lost), RETURN]

    def find_here(self, point, pos):
        self.aim = (point, None, None)
        self.fits = {}
        self.finder.open(pos, self.offered(), "Add a node here")

    def wished(self, lead, point, pos):
        """A wire was dropped on nothing. Offer what it fits."""
        name, key, out = lead
        self.fits, graph = {}, self.graph
        for spec in self.specs.values():
            made, fresh = graph.add(spec)
            if out:
                options = [(s.key, accepts(made, Link(name, key), fresh, s.key, self.specs)[0]) for s in made.sockets(fresh, self.specs)]
            else:
                options = [(o.key, accepts(made, Link(fresh, o.key), name, key, self.specs)[0]) for o in made.outputs(fresh, self.specs)]
            best = next((k for k, fit in options if fit), None)
            if best:
                self.fits[spec.id] = best
        self.aim = (point, Link(name, key), None) if out else (point, None, (name, key))
        kinds = [self.specs[kind] for kind in self.fits] + ([RETURN] if out else [])
        self.finder.open(pos, kinds, f"What should {key} go into?" if out else f"What should go into {key}?")

    def found(self, kind):
        point, link, sink = self.aim or (None, None, None)
        self.add(kind, point, link, sink)
        self.canvas.setFocus()

    def carry(self, kind, at):
        """A node on its way from the list to the canvas."""
        self.card.hide()
        spec = RETURN if kind == "return" else self.specs[kind]
        over = self.over_canvas(at)
        self.ghost.setText(spec.title)
        color = MINT if over is not None else "#56677e"
        self.ghost.setStyleSheet(f"background:#1c2430; color:{INK if over is not None else MUTED}; border:2px solid {color}; border-radius:9px; padding:8px 16px")
        self.ghost.adjustSize()
        window = self.window()
        if self.ghost.parentWidget() is not window:
            self.ghost.setParent(window)
        self.ghost.move(window.mapFromGlobal(at) - QPoint(18, 14))
        self.ghost.show()
        self.ghost.raise_()

    def over_canvas(self, at):
        view = self.canvas.viewport()
        pos = view.mapFromGlobal(at)
        return pos if view.rect().contains(pos) and self.board.pages.currentIndex() == 0 else None

    def put_down(self, kind, at):
        self.ghost.hide()
        pos = self.over_canvas(at)
        if pos is not None:
            self.add(kind, self.canvas.mapToScene(pos) - QPointF(18, 14))
            self.canvas.setFocus()

    # Nodes of your own -----------------------------------------------------------------------

    def new_node(self, point=None):
        """Start an empty node. It is saved when you go back, and then it is in the list."""
        def make(name):
            doc = store.create_node(name)
            if any(level.doc.path == doc.path for level in (*self.levels, *self.kept.values())):
                raise NodeProblem(f"{name} is already open. Go back to save it first.")
            doc.graph = doc.graph.set_results([Result("result")])
            self.board.sheet.keep()
            self.remember_view()
            self.settle_level()
            level = Level(doc, place=point)
            self.levels, self.at = [*self.levels[:self.at + 1], level], self.at + 1
            self.kept[doc.path] = level
            self.show_level()
            self.say("Build it from other nodes, and wire what should come out into Return.")
        self.ask.open("New node", "Letters, digits and _. It appears under My nodes once it is saved.", "Create", make, "my_node")

    def enter(self, name):
        """Go inside. A node of your own opens as a graph, and a built-in one shows its definition."""
        if name in (INTO, BACK):
            self.canvas.choose(name)
            return
        spec = self.specs.get(self.graph.names[name].type)
        if spec is None:
            return
        self.open_kind(spec, name)

    def open_kind(self, spec, name=""):
        self.card.hide()
        if spec.lost:
            self.say(spec.lost, RED)
            return
        if self.board.pages.currentIndex() == 2 and not self.board.sheet.leave():
            return
        if spec.flow is None:
            self.canvas.choose(name) if name else None
            self.board.source.setHtml(
                f'<div style="color:{INK}; font-size:20px; font-weight:700">{spec.title}</div>'
                f'<p style="color:#b8caff">{spec.id}: {spec.signature}</p><p style="color:#c3cfdd">{spec.doc}</p>'
                f'<p style="color:{MUTED}">{"This is built in. It is one short function, and here it is to read." if spec.path is None else f"A node written in Python: {spec.path}"}'
                f' <a href="back" style="color:{MINT}">Back to the graph</a></p>' + colored(spec.source))
            self.board.pages.setCurrentIndex(1)
            self.board.source.setFocus()
            return
        path = spec.path or mine.folder() / ".built-in" / f"{spec.id}.coco"  # Never written. It only has to differ from others.
        if any(level.doc.path == path for level in self.levels[:self.at + 1]):
            return
        try:
            if spec.path is None:
                level = Level(store.Document(path, spec.flow.graph, self.specs | spec.flow.specs), readonly=True)
                level.doc.text = store.source(level.doc)
            else:
                level = self.kept.get(path) or Level(store.open_graph(path))
        except (NodeProblem, OSError) as error:
            self.say(str(error), RED)
            return
        level.box = name
        self.remember_view()
        self.settle_level()
        self.levels, self.at = [*self.levels[:self.at + 1], level], self.at + 1
        if not level.readonly:
            self.kept[path] = level
        self.specs_again()
        self.show_level()

    @property
    def home_folder(self):
        """Where the file names in a graph start: the folder of the post-processor, also inside a node."""
        return self.levels[0].doc.path.parent

    def edit_file(self, name):
        path = self.home_folder / name
        try:
            self.board.sheet.keep()
            self.board.sheet.open(path)
        except NodeProblem as error:
            self.say(str(error), RED)
        except (OSError, UnicodeDecodeError):
            self.say(f"{path.name} is not a text file.", RED)

    def back_to_graph(self):
        self.board.pages.setCurrentIndex(0)
        self.canvas.setFocus()

    def settle_level(self):
        """Write the places of the nodes when only those changed."""
        level = self.level
        if level.moved and not self.dirty(level):
            store.save_layout(level.doc)
            level.moved = False

    def leave(self, index=None):
        """Go back out. What was changed in a node is saved on the way, so the graph outside sees it."""
        if self.board.pages.currentIndex() == 2 and (not self.board.sheet.leave() or index is None or isinstance(index, bool)):
            return
        if self.board.pages.currentIndex() == 1:
            self.back_to_graph()
            return
        index = self.at - 1 if index is None or isinstance(index, bool) else index
        while self.at > max(index, 0):
            level = self.level
            if not level.readonly and (self.dirty() or not level.doc.path.exists()) and not self.save():
                return
            self.settle_level()
            self.remember_view()
            self.kept.pop(level.doc.path, None)
            self.levels, self.at = self.levels[:self.at], self.at - 1
            self.specs_again()
            if level.place is not None:
                self.show_level()
                self.fits = {}
                self.add(level.doc.graph.name, level.place)
            self.show_level()

    def specs_again(self):
        """Read the library again, and let every open graph follow nodes whose sockets have changed."""
        fresh = store.catalogue()
        for level in {id(v): v for v in (*self.levels, *self.kept.values())}.values():
            old = level.doc.specs
            gone = {kind for kind in level.doc.graph.kinds(old) if kind not in fresh and kind in old}
            lost = {kind: replace(old[kind], flow=None, lost=old[kind].lost or f"There is no node named {kind} any more.") for kind in gone}
            level.doc.graph = level.doc.graph.follow(old, fresh | lost)
            level.doc.specs = fresh | lost
        self.palette_list.fill({**fresh, "return": RETURN})

    def used_in(self):
        return mine.users(self.graph.name) if self.doc.path.exists() else []

    def pack(self):
        """Make one node out of the selected ones, and put it in their place."""
        names = [n for n in self.selection if isinstance(n, str) and n in self.graph.names]
        if not names:
            return
        try:
            self.graph.pack(names, "node", self.typing)
        except NodeProblem as error:  # Said before anyone thinks of a name.
            self.say(str(error), RED)
            return

        def make(name):
            check_name(name, taken=self.specs)
            inner, given, used = self.graph.pack(names, name, self.typing)
            doc = store.Document(mine.folder() / f"{name}.coco", inner, self.specs, {n: self.doc.places[n] for n in names})
            store.save(doc)
            self.specs_again()
            left = min(self.doc.places[n][0] for n in names)
            top = min(self.doc.places[n][1] for n in names)
            graph, fresh = self.graph.swap(names, self.specs[name], given, used)
            self.doc.places[fresh] = (left, top)
            self.alter(graph, select=[fresh])
            self.say(f"{name} is in My nodes now. Double-click it to go inside.")
        self.ask.open("Make one node of these", "It keeps the wires that go in and out, and is saved under My nodes.", "Make node", make, "my_node")

    def save_as_node(self):
        """Keep a copy of this whole graph as a node."""
        def make(name):
            check_name(name, taken=self.specs)
            store.save(store.Document(mine.folder() / f"{name}.coco", replace(self.graph, name=name), self.specs, dict(self.doc.places)))
            self.specs_again()
            self.refresh()
            self.say(f"{name} is in My nodes now.")
        self.ask.open("Save as a node", "A copy of this graph goes into My nodes. This one stays as it is.", "Save node", make,
                      self.graph.name if not self.doc.entry else "my_node")

    def own(self):
        """Copy a built-in node into My nodes, use the copy where the node was, and go on inside it."""
        kind, box, graph, places = self.graph.name, self.level.box, self.graph, dict(self.doc.places)

        def make(name):
            check_name(name, taken=store.catalogue())
            path = store.save(store.Document(mine.folder() / f"{name}.coco", replace(graph, name=name), self.specs, places))
            if self.at:
                self.levels, self.at = self.levels[:self.at], self.at - 1
                self.specs_again()
                self.show_level()
                if box in self.graph.names and self.graph.names[box].type == kind and not self.level.readonly:
                    self.alter(self.graph.change(box, name), select=[box])
                self.open_kind(self.specs[name], box)
            else:
                self.open(path)
            self.say(f"{name} is yours. Change what you like.")
        self.ask.open("Make it your own", f"A copy of {self.specs[kind].title} goes into My nodes and takes its place here.", "Make a copy", make, f"my_{kind}")

    def save(self):
        """Write what is shown. False when it could not be saved."""
        if self.level.readonly:
            self.own()
            return False
        doc = self.doc
        try:
            self.board.sheet.keep()
            store.save(doc)
        except (NodeProblem, OSError, ValueError) as error:
            self.say(str(error), RED)
            return False
        self.level.moved, self.level.key = False, None  # What is typed from here on is a step of its own.
        self.specs_again()
        self.refresh()
        problems = len(self.typing.problems)
        self.say("Saved." if not problems else f"Saved. {problems} thing{'s are' if problems > 1 else ' is'} still to be connected before it can run.",
                 MINT if not problems else GOLD)
        self.saved.emit(doc)
        return True

    def discard(self):
        """Forget what was not saved, everywhere."""
        self.kept.clear()
        self.board.sheet.path = None
        self.levels, self.at = [], -1

    # Presets ---------------------------------------------------------------------------------

    def preset_menu(self, name):
        node = self.graph.names[name]
        spec = self.specs[node.type]
        known = presets.names(spec.id)
        return [[Item(f"Presets for {spec.title}", name=True)],
                [Item(other, lambda other=other: self.apply_preset(name, other)) for other in known] or [Item("No presets yet", enabled=False)],
                [Item("Save these values as a preset…", self.properties.ask_preset)],
                [Item("Delete", sub=[[Item(other, lambda other=other: self.forget_preset(name, other), danger=True) for other in known]]) if known else None]]

    def keep_preset(self, name, title):
        node = self.graph.names[name]
        try:
            presets.save(node.type, title, {f.name: INPUT if f.name in node.dynamic else node.values.get(f.name, f.default)
                                             for f in self.specs[node.type].fields})
        except (NodeProblem, OSError) as error:
            self.say(str(error), RED)
            return
        self.say(f"Preset {title.strip()} saved. Every {self.specs[node.type].title} node can use it.")
        self.properties.shape_shown = None
        self.properties.display()

    def apply_preset(self, name, title):
        spec, graph = self.specs[self.graph.names[name].type], self.graph
        for key, value in presets.load(spec, title).items():
            graph = graph.set(name, key, MISSING if value is None else value, self.specs)
        self.alter(graph)
        self.canvas.setFocus()  # The node is what was worked on, so Delete and the other keys mean the node.
        self.say(f"{title} applied.")

    def forget_preset(self, name, title):
        presets.forget(self.graph.names[name].type, title)
        self.properties.shape_shown = None
        self.properties.display()

    # Menus -----------------------------------------------------------------------------------

    def groups(self, act):
        """Every kind of node as submenus, for a menu on the canvas."""
        from .visual_find import ORDER, TITLES, picture
        kinds = {}
        for spec in self.offered():
            kinds.setdefault(spec.group, []).append(Item(spec.title, lambda spec=spec: act(spec.id), icon=picture(spec)))
        order = sorted(kinds, key=lambda g: ORDER.index(g) if g in ORDER else 99)
        return [Item(TITLES.get(group, group), sub=[sorted(kinds[group], key=lambda i: i.title)]) for group in order]

    def menu(self, what, which, at, point):
        self.fits = {}
        groups = {"canvas": self.canvas_menu, "node": self.node_menu, "wire": self.wire_menu, "plug": self.plug_menu}[what](which, point)
        graph_menus.show(self, groups, at)

    def canvas_menu(self, _, point):
        pos = self.canvas.mapFromScene(point)
        return [[Item("Find a node…", lambda: self.find_here(point, pos), "Space"),
                 Item("Add node", sub=[self.groups(lambda kind: self.add(kind, point))]),
                 Item("New node of your own…", lambda: self.new_node(point))],
                [Item("Paste", self.paste, "Ctrl+V", enabled=bool(self.clipboard)),
                 Item("Select all", lambda: self.pressed("all"), "Ctrl+A")],
                [Item("Zoom to fit", self.canvas.fit, "F"), Item("Tidy up", self.tidy)],
                [Item("Save as a node…", self.save_as_node)]]

    def node_menu(self, name, point=None):
        if name == INTO:
            return [[Item("Input", name=True)], [Item("Edit inputs", lambda: self.show_node(INTO), enabled=not self.doc.entry)]]
        if name == BACK:
            return [[Item("Return", name=True)], [Item("Add an output", self.add_output)], [Item("Remove", self.remove, "Del", danger=True)]]
        node = self.graph.names[name]
        spec = self.specs.get(node.type)
        several = [n for n in self.selection if isinstance(n, str) and n in self.graph.names]
        if spec is None:
            return [[Item(name, name=True)], [Item("Remove", self.remove, "Del", danger=True)]]
        tick = lambda on: GLYPHS["check"] if on else ""
        switches = [Item(f.name, lambda f=f: self.switch(name, f.name, f.name not in node.dynamic), tick(f.name in node.dynamic)) for f in spec.fields]
        kept = [Item(s.key, lambda s=s: self.alter(self.graph.pass_on(name, s.key, s.key not in node.keep, self.specs)), tick(s.key in node.keep))
                for s in self.sockets(name)]
        if len(several) > 1:
            return [[Item(f"{len(several)} nodes", name=True)], [Item("Make one node of these…", self.pack)],
                    [Item("Copy", self.copy, "Ctrl+C"), Item("Duplicate", self.duplicate, "Ctrl+D")],
                    [Item("Remove", self.remove, "Del", danger=True)]]
        return [[Item(f"{spec.title} · {name}", name=True)],
                [Item("Go inside" if spec.flow is not None else "Show definition", lambda: self.enter(name), "Enter")],
                [Item("Properties set to input", sub=[switches]) if switches else None,
                 Item("Pass inputs through", sub=[kept]) if kept else None,
                 Item("Presets", sub=self.preset_menu(name)[1:]) if spec.fields else None],
                [Item("Rename…", lambda: self.show_node(name, "name"), "F2"), Item("Copy", self.copy, "Ctrl+C"),
                 Item("Duplicate", self.duplicate, "Ctrl+D"), Item("Make a node of this…", self.pack)],
                [Item("Disconnect", lambda: self.unwire(name)), Item("Remove", self.remove, "Del", danger=True)]]

    def wire_menu(self, which, point):
        target, key = which
        link = next((s.link for s in self.sockets(target) if s.key == key), None)
        if link is None:
            return []
        return [[Item(f"{link.box} → {target}", name=True)],
                [Item("Insert a node here…", lambda: self.insert_on(link, target, key, point))],
                [Item("Disconnect", self.remove, "Del", danger=True)]]

    def insert_on(self, link, target, key, point):
        """Offer the nodes that fit between the two ends of a wire."""
        self.wished((link.box, link.port, True), point, self.canvas.mapFromScene(point))
        through = {}
        for kind, socket in self.fits.items():
            graph, fresh = self.graph.add(self.specs[kind])
            graph = graph.connect(link, fresh, socket, self.specs)
            if out := next((o.key for o in graph.outputs(fresh, self.specs) if accepts(graph, Link(fresh, o.key), target, key, self.specs)[0]), None):
                through[kind] = socket, out

        def put(kind):
            self.finder.chosen.disconnect(put)
            self.finder.closed.disconnect(undo)
            self.finder.chosen.connect(self.found)
            socket, out = through[kind]
            graph, fresh = self.graph.add(self.specs[kind])
            graph = graph.connect(link, fresh, socket, self.specs).connect(Link(fresh, out), target, key, self.specs)
            left = self.canvas.items_by[link.box]
            x = left.pos().x() + left.width + 80
            end = self.doc.places[target][0]
            before = dict(self.doc.places)
            if (lack := x + 260 - end) > 0:  # Make room: what stands to the right moves over.
                self.doc.places.update({n: (a + lack, b) for n, (a, b) in before.items() if a >= end and n != link.box})
            self.doc.places[fresh] = (x, self.doc.places[target][1])
            self.alter(graph, select=[fresh])
            self.level.undo[-1] = (self.level.undo[-1][0], before, self.level.undo[-1][2])
            self.canvas.setFocus()

        def undo():
            self.finder.chosen.disconnect(put)
            self.finder.closed.disconnect(undo)
            self.finder.chosen.connect(self.found)
        self.finder.chosen.disconnect(self.found)
        self.finder.chosen.connect(put)
        self.finder.closed.connect(undo)
        self.finder.open(self.canvas.mapFromScene(point), [self.specs[kind] for kind in through], "Put on this wire")

    def plug_menu(self, which, point):
        name, key, out = which
        pos = self.canvas.mapFromScene(point)
        title = [Item(f"{name} · {key}", name=True)]
        if out:
            node = self.graph.names.get(name)
            kept = next((o.kept for o in self.graph.outputs(name, self.specs) if o.key == key), "")
            return [title, [Item("Add a node that takes this…", lambda: self.wished(which, point, pos))],
                    [Item("Stop passing it through", lambda: self.alter(self.graph.pass_on(name, kept, False, self.specs)))] if kept and node else [],
                    [Item("Disconnect everything", lambda: self.alter(self.graph.without({Link(name, key)})),
                          enabled=any(link == Link(name, key) for link, _, _ in self.graph.links()))]]
        socket = next((s for s in self.sockets(name) if s.key == key), None)
        if socket is None:
            return []
        node = self.graph.names.get(name)
        return [title, [Item("Add a node that gives this…", lambda: self.wished(which, point, pos))],
                [Item("Pass it through", lambda: self.alter(self.graph.pass_on(name, key, key not in node.keep, self.specs)),
                      GLYPHS["check"] if key in node.keep else "") if node else None,
                 Item("Set a value instead", lambda: self.switch(name, key, False)) if socket.property else None],
                [Item("Disconnect", lambda: self.alter(self.graph.connect(None, name, key, self.specs)), enabled=socket.link is not None)]]

    def palette_menu(self, kind, at):
        spec = RETURN if kind == "return" else self.specs.get(kind)
        if spec is None:
            return
        own = spec.path is not None
        graph_menus.show(self, [[Item(spec.title, name=True)], [Item("Add to the graph", lambda: self.add(kind)),
                                Item("Open" if spec.flow is not None else "Show definition", lambda: self.open_kind(spec)) if kind != "return" else None],
                                [Item("Move to Trash", lambda: self.trash(spec), danger=True)] if own else []], at)

    def trash(self, spec):
        """A node that others use stays."""
        users = [*mine.users(spec.id), *store.users(self.root, spec.id)]
        if spec.id in self.graph_kinds() and self.levels[0].doc.title not in users:
            users.append(self.levels[0].doc.title)
        if users:
            self.say(f"{spec.title} is used in {', '.join(users)}. Take it out there first.", RED)
            return
        from PySide6.QtCore import QFile
        for path in (spec.path, spec.path.with_suffix(".py"), store.layout_path(spec.path)):
            if path.exists() and not QFile.moveToTrash(str(path)):
                self.say(f"{path.name} could not be moved to the Trash.", RED)
                return
        self.specs_again()
        self.say(f"{spec.title} is in the Trash.")

    def graph_kinds(self):
        return {kind for level in self.levels for kind in level.doc.graph.kinds(level.doc.specs)}

    def unwire(self, name):
        graph = self.graph
        for socket in self.sockets(name):
            graph = graph.connect(None, name, socket.key, self.specs)
        self.alter(graph.without({link for link, _, _ in graph.links() if link.box == name}))

    def show_node(self, name, focus=None):
        self.reveal.emit()
        self.canvas.choose(name)
        if (item := self.canvas.items_by.get(name)) and not self.canvas.viewport().rect().intersects(self.canvas.screen_of(item)):
            self.canvas.centerOn(item)
        if focus:
            self.properties.display(focus=focus)
            self.properties.fields[focus].selectAll()

    def tidy(self):
        self.moved(arrange(self.graph, self.specs, self.typing))
        self.refresh()
        self.canvas.fit()

    def pressed(self, key):
        center = self.canvas.viewport().mapFromGlobal(self.canvas.cursor().pos())
        if not self.canvas.viewport().rect().contains(center):
            center = self.canvas.viewport().rect().center()
        chosen = [n for n in self.selection if isinstance(n, str)]
        act = {"remove": self.remove, "fit": self.canvas.fit, "duplicate": self.duplicate, "copy": self.copy, "paste": self.paste,
               "all": lambda: self.canvas.choose(*self.canvas.items_by), "add": lambda: self.find_here(self.canvas.mapToScene(center), center),
               "enter": lambda: self.enter(chosen[0]) if len(chosen) == 1 else None,
               "rename": lambda: self.show_node(chosen[0], "name") if len(chosen) == 1 and chosen[0] in self.graph.names else None}
        act[key]()

    def show_card(self, spec, area):
        """What a node in the list is, beside its row."""
        if spec is None:
            self.card.hide()
            return
        window = self.window()
        if self.card.parentWidget() is not window:
            self.card.setParent(window)
        self.card.tell(*about_spec(spec))
        area.moveTopLeft(window.mapFromGlobal(area.topLeft()))
        self.card.beside(area)

    # Code ------------------------------------------------------------------------------------

    def toggle_code(self):
        self.board.code.setVisible(not self.board.code.isVisible())
        self.show_code.setChecked(self.board.code.isVisible())
        if self.board.code.isVisible():
            self.write_code()
            height = self.board.split.height()
            self.board.split.setSizes([height * 3 // 5, height * 2 // 5])

    def write_code(self):
        try:
            self.board.code.setHtml(colored(store.source(self.doc)))
        except NodeProblem as error:
            self.board.code.setHtml(f'<p style="color:{RED}">{error}</p>')

    # Trying ----------------------------------------------------------------------------------

    def build_try(self):
        self.try_row = QFrame()
        self.try_row.setStyleSheet("background:#18202b; border:0; border-top:1px solid #303e51;")
        rows = box(self.try_row, vertical=True, gap=6, margin=(12, 8, 12, 9))
        self.words = QLineEdit()
        self.words.setPlaceholderText("Say something to try it with…")
        self.words.setAccessibleName("Words to try it with")
        self.words.setFont(font(13))
        self.words.setStyleSheet("background:#10161f; border:1px solid #354254; border-radius:8px; padding:6px 10px")
        self.words.returnPressed.connect(self.run)
        self.go = Button(GLYPHS["play"] + "  Try it", self.run, name="Try it")
        self.go.setToolTip("Run the graph as it is now. Files are written and models are called. Nothing is pasted.   Ctrl+Enter")
        self.go.setFont(font(13, 600))
        self.go.setFixedSize(104, 32)
        self.go.setStyleSheet("border:1px solid #3a485b; background:#283444; border-radius:8px; padding:0")
        rows.addLayout(line((self.words, 1), self.go))
        self.outcome = label("", 13, INK, wrap=True)
        self.outcome.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.outcome.setAccessibleName("What came out")
        self.outcome.setStyleSheet("background:transparent; border:0; color:#edeff6")
        self.outcome.hide()
        rows.addWidget(self.outcome)
        self.board.column.addWidget(self.try_row)

    def trial(self):
        """The code to run, the file it stands for, and the names of the nodes around what is shown."""
        first = self.levels[0]
        if first.doc.entry:
            for level in self.levels[1:self.at + 1]:  # A node inside runs from its file.
                if not level.readonly and (self.dirty(level) or not level.doc.path.exists()):
                    store.save(level.doc)
            if self.at:
                self.specs_again()
            return store.python(first.doc), first.doc.path.with_suffix(".py"), tuple(level.box for level in self.levels[1:self.at + 1])
        # A node on its own gets the words in its first input, and everything it returns is shown.
        if not self.level.readonly and (self.dirty() or not self.doc.path.exists()):
            store.save(self.doc)
            self.specs_again()
        spec = self.specs[self.graph.name]
        graph, name = Graph().add(spec)
        specs = self.specs
        takes = next((s.key for s in graph.sockets(name, specs) if accepts(graph, Link(INTO, "transcript"), name, s.key, specs)[0]), None)
        if takes:
            graph = graph.connect(Link(INTO, "transcript"), name, takes, specs)
        if any(s.link is None and not s.optional for s in graph.sockets(name, specs)):
            raise NodeProblem("This node needs more than text. Put it into a post-processor and try that.")
        graph = graph.set_results([Result(out.key, Link(name, out.key)) for out in graph.outputs(name, specs)] or None)
        doc = store.Document(self.root / "node-trial" / store.ENTRY, graph, specs)
        return store.python(doc), doc.path.with_suffix(".py"), (name,)

    def run(self):
        if self.running:
            loop, task = self.running
            loop.call_soon_threadsafe(task.cancel)
            return
        text = self.words.text()
        try:
            self.board.sheet.keep()  # The nodes read the file, and it should say what is on the screen.
            python, file, self.cut = self.trial()
        except (NodeProblem, OSError, ValueError) as error:
            self.show_outcome(str(error), RED)
            return
        from ...post.worker import launch
        root = self.root

        def work():
            async def go():
                self.running = asyncio.get_running_loop(), asyncio.current_task()
                return await launch(root, file, text, draft=python)
            try:
                reply, problem = asyncio.run(go()), None
            except asyncio.CancelledError:
                reply, problem = {}, NodeProblem("Stopped.")
            except Exception as error:  # Whatever it was, the person who pressed the button has to see it.
                reply, problem = {}, error
            try:
                self.ran.emit(reply, problem)
            except RuntimeError:
                pass  # The window was closed meanwhile.
        self.events = []
        self.running = True
        self.canvas.values, self.canvas.states = {}, {name: {"state": "running"} for name in self.graph.names}
        self.canvas.viewport().update()
        self.go.setText("Stop")
        self.show_outcome("Running…", MUTED)
        Thread(target=work, daemon=True, name="GRUVE graph trial").start()

    def finished(self, reply, problem):
        self.running = None
        self.go.setText(GLYPHS["play"] + "  Try it")
        self.events = list(reply.get("events", ()) if problem is None else getattr(problem, "events", ()))
        self.show_run()
        if problem is not None:
            self.show_outcome(str(problem) or type(problem).__name__, RED)
            return
        said = []
        for item in reply.get("pastes", ()):
            method = words(item["method"]) if item["method"] else "the method for dictation"
            said.append(f"Would paste with {method}:  {brief(item['text'], 600)}")
        for item in reply.get("values", ()):
            said.append(f"{item['origin'] or 'result'} =  {brief(item['text'], 600)}")
        self.show_outcome("\n".join(said) or "It ran. Nothing was pasted and nothing was returned.", MINT)

    def show_outcome(self, text, color):
        self.outcome.setText(text)
        self.outcome.setStyleSheet(f"background:transparent; border:0; color:{color}")
        self.outcome.show()

    def show_run(self):
        """Mark the nodes of the graph that is shown with what the last run did in them."""
        if self.running:
            return
        prefix = "/".join(self.cut_to_here())
        states, values = {}, {}
        for event in self.events:
            path, _, name = event["name"].rpartition("/")
            if path != prefix:
                continue
            if event["state"] == "value":
                values[Link(name, event["port"])] = event["value"]
            else:
                states[name] = event
        self.canvas.states, self.canvas.values = states, values
        self.canvas.viewport().update()

    def cut_to_here(self):
        if self.levels and self.levels[0].doc.entry:
            return tuple(level.box for level in self.levels[1:self.at + 1])
        return self.cut


__all__ = ["Level", "VisualEditor"]
