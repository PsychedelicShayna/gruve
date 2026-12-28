"""The native post-processor workspace. A canvas edit is a Python source edit."""
from __future__ import annotations

from hashlib import sha256
import json
import math
from pathlib import Path

from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QMenu, QSizePolicy, QSplitter, QStackedWidget, QWidget

from ...core import files
from ...post import library, studio, syntax
from .graph_actions import Actions
from .graph_canvas import Canvas
from .graph_files import Sidebar
from .graph_inputs import Inputs
from .graph_reference import Reference
from .graph_run import Bench
from .launcher_apply import Owner
from .theme import Button, GOLD, MINT, MUTED, SKY, box, label, line


class Studio(Actions, Owner):
    title = "Studio   /   Post-processors"
    width_hint = 1410
    height_hint = 920
    hint = "Ctrl K   Find file       Ctrl S   Save       Ctrl ↵   Run test       F12   Definition"

    def __init__(self, shell, name=None, *, new=False):
        super().__init__(shell)
        self.home.ensure_presets()
        self.root = self.home.presets
        self.docs, self.trail = {}, []
        self.doc = self.source = self.last_graph = None
        self.busy = self.opening = False
        self.active = self.home.preset()
        self.current_name = name or self.active
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.body.setSpacing(8)
        self.setStyleSheet("""
            QSplitter::handle {background:transparent;}
            QSplitter::handle:hover {background:#38465b; border-radius:3px;}
            QWidget#desk QPushButton {padding:5px 9px;}
        """)
        self.side = QSplitter(Qt.Horizontal)
        self.side.setHandleWidth(12)
        self.side.setChildrenCollapsible(False)
        self.body.addWidget(self.side, 1)
        self.reference = Reference()
        self.sidebar = Sidebar(self.root, self.reference)
        self.side.addWidget(self.sidebar)
        desk = QWidget()
        desk.setObjectName("desk")
        self.side.addWidget(desk)
        self.side.setSizes([253, 1050])
        self.side.setStretchFactor(0, 0)
        self.side.setStretchFactor(1, 1)
        content = box(desk, vertical=True, gap=8)

        self.prev = Button("‹", self.previous, name="Previous file")
        self.prev.setToolTip("Return to the previous file or graph")
        self.tabs = Button("▾", self.tabs_menu, name="Open files and drafts")
        self.tabs.setToolTip("Open files and drafts")
        self.heading = label("", 19, weight=600)
        self.heading.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.heading.setMinimumWidth(38)
        self.tag = label("", 13, MINT, 500)
        self.save_button = Button("Save", self.save)
        self.apply_button = Button("Apply", self.apply, "primary", name="Apply post-processor")
        self.file_menu = Button("•••", self.document_menu, name="Document actions")
        content.addLayout(line(self.prev, (self.heading, 1), self.tabs, self.tag, self.save_button,
                               self.apply_button, self.file_menu, gap=7))

        self.graph_tab = Button("Graph", lambda: self.show_mode(True))
        self.code_tab = Button("Source", lambda: self.show_mode(False))
        self.add = Button("+ Node", self.add_menu, name="Add a node")
        self.undo = Button("↶", self.undo_edit, name="Undo")
        self.redo = Button("↷", lambda: self.undo_edit(True), name="Redo")
        self.undo.setToolTip("Undo")
        self.redo.setToolTip("Redo")
        self.arrange = Button("Arrange", self.arrange_nodes)
        self.arrange.setToolTip("Lay out branches from left to right")
        self.fit = Button("Fit", lambda: self.canvas.fit(), name="Fit graph")
        self.test = Button("Test", self.toggle)
        for button in (self.graph_tab, self.code_tab, self.test):
            button.setCheckable(True)
        self.test.setChecked(True)
        content.addLayout(line(self.graph_tab, self.code_tab, None, self.add, self.undo, self.redo,
                               self.arrange, self.fit, self.test, gap=5))
        self.context = label("", 13, MUTED)
        self.context.setMinimumWidth(1)
        self.context.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        content.addWidget(self.context)

        self.vertical = QSplitter(Qt.Vertical)
        self.vertical.setHandleWidth(9)
        self.vertical.setChildrenCollapsible(False)
        content.addWidget(self.vertical, 1)
        self.workspace = QStackedWidget()
        self.vertical.addWidget(self.workspace)
        self.page = QWidget()
        layout = box(self.page, vertical=True, gap=7)
        self.canvas = Canvas()
        self.canvas.setMinimumSize(160, 135)
        self.inputs = Inputs()
        layout.addWidget(self.canvas, 1)
        layout.addWidget(self.inputs)
        self.workspace.addWidget(self.page)
        self.bench = Bench(self)
        self.vertical.addWidget(self.bench)
        self.vertical.setSizes([483, 210])
        self.vertical.setStretchFactor(0, 1)
        self.vertical.setStretchFactor(1, 0)

        self.sidebar.action.connect(self.file_action)
        self.reference.definition.connect(lambda key: self.file_action("definition", key))
        self.reference.insert.connect(self.insert)
        self.bench.execute.connect(self.test_file)
        self.bench.results.connect(self.canvas.receipts_for)
        self.canvas.picked.connect(self.selected)
        self.canvas.action.connect(self.diagram_action)
        self.canvas.layout_changed.connect(self.moved)
        self.inputs.action.connect(self.diagram_action)
        self.session.saved.connect(self.active_changed)
        for key, callback in (("Ctrl+S", self.save), ("Ctrl+Return", self.test_file), ("F5", self.test_file),
                              ("F12", self.definition), ("Ctrl+Shift+S", self.save_as),
                              ("Ctrl+Z", self.undo_edit), ("Ctrl+Shift+Z", lambda: self.undo_edit(True))):
            graph_only = "Z" in key
            shortcut = QShortcut(QKeySequence(key), self.page if graph_only else self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(callback)
        self.refresh()
        self.open_processor(None if new else self.current_name)
        if new:
            QTimer.singleShot(0, self, self.save_as)

    def refresh(self):
        self.items = library.entries(self.root)
        self.sidebar.fill(self.items, self.active, self.location() if self.doc else None)

    def active_changed(self):
        if not self.departed:
            self.active = self.home.preset()
            self.refresh()
            self.status()

    def find(self):
        self.sidebar.find()

    def location(self):
        return self.root / self.doc.adapter if self.doc.adapter else self.doc.path

    def open_processor(self, name):
        try:
            doc = studio.from_processor(self.root, name)
        except (OSError, ValueError) as exc:
            file = self.root / name if name else None
            options = [entry.path for entry in self.items if entry.path == file or entry.path.parent == file]
            options = [p for p in options if p.suffix in (".py", ".action") and p.is_file() and not p.is_symlink()]
            if options:
                doc = studio.open_file(self.root, sorted(options)[0])
            else:
                doc = studio.from_processor(self.root, None)
            self.shell.warn(str(exc))
        self.visit(doc)

    def visit(self, doc, *, remember=True):
        if doc.path in self.docs:
            doc = self.docs[doc.path]
        if self.doc is not doc and self.doc and remember:
            self.trail = [*self.trail[-60:], self.doc.path]
        if doc.path not in self.docs and doc.graph:
            self.read_positions(doc)
        self.docs[doc.path] = doc
        self.doc = doc
        self.sidebar.reveal(self.location())
        self.render()

    def previous(self):
        def go():
            while self.trail:
                if doc := self.docs.get(self.trail.pop()):
                    self.visit(doc, remember=False)
                    return
            self.status()
        self.flush(go)

    def tabs_menu(self):
        menu = QMenu(self)
        for doc in self.docs.values():
            name = self.display_name(doc)
            item = menu.addAction(("●   " if doc.dirty else "") + name)
            item.setEnabled(doc is not self.doc)
            item.triggered.connect(lambda _, d=doc: self.flush(lambda: self.visit(d)))
        self.popup(menu, self.tabs)

    def display_name(self, doc):
        if doc.adapter and not doc.dirty:
            return doc.adapter
        if doc.path.is_relative_to(self.root):
            return str(doc.path.relative_to(self.root))
        return doc.path.name

    def status(self):
        d = self.doc
        if not d or self.opening:
            return
        example = d.path.is_relative_to(studio.EXAMPLES)
        editor_changed = not d.graph and self.source and self.source.code.text() != d.source
        dirty = bool(d.dirty or editor_changed)
        pending = d.pending
        adapter = d.adapter and not dirty
        target = d.adapter if adapter else d.path.name
        is_active = target == self.active and (adapter or d.path.parent == self.root and not pending)
        self.full_title = self.display_name(d)
        self.heading.setToolTip(self.full_title)
        self.prev.setEnabled(bool(self.trail))
        self.tabs.setText("▾" if all(other is d or not other.dirty for other in self.docs.values()) else "● ▾")
        self.tag.setText("Example" if example else "Read only" if d.readonly else "Unsaved" if dirty else
                         "In use" if is_active else "Draft" if pending and not adapter else "Saved")
        self.tag.setStyleSheet("color:" + (GOLD if dirty or pending and not adapter else MINT if is_active else SKY))
        self.save_button.setText("Make a copy" if example else "Save copy" if d.adapter else
                                 "Save as…" if pending else "Save")
        self.save_button.setAccessibleName(self.save_button.text())
        self.save_button.setEnabled(not self.busy and (example or not d.readonly and (dirty or pending)))
        applicable = adapter or (not pending and d.path.parent == self.root and d.path.name.endswith(".post.py"))
        self.apply_button.setEnabled(bool(applicable and not is_active and not dirty and not self.busy))
        self.apply_button.setToolTip("Already in use" if is_active else "Save the graph before applying it"
                                    if dirty or pending and not adapter else "Select for dictation")
        self.apply_button.setVisible(not d.readonly and (d.graph or d.path.name.endswith(".post.py")))
        self.graph_tab.setChecked(d.graph)
        self.graph_tab.setEnabled(d.graph or d.python or bool(self.last_graph))
        self.graph_tab.setToolTip("Show Python bindings as a graph or go back to the calling graph.")
        self.code_tab.setText("Source" if d.python else "Text")
        self.code_tab.setChecked(not d.graph)
        self.undo.setEnabled(bool(d.past) if d.graph else not d.readonly)
        self.redo.setEnabled(bool(d.future) if d.graph else not d.readonly)
        self.add.setEnabled(not d.readonly)
        for btn in (self.add, self.fit, self.arrange):
            btn.setVisible(d.graph)
        python = d.python and (not d.readonly or example)
        self.test.setVisible(python)
        self.bench.setVisible(python and self.test.isChecked())
        self.bench.go.setEnabled(python)
        if d.adapter:
            description = ("Graph copy of " + d.adapter + "   ·   Save a copy to change the wiring. Linked files are shared.")
        elif example:
            demo = d.path.relative_to(studio.EXAMPLES).parts[0].removesuffix(".post.py")
            description = studio.DEMOS[demo][0] + "   ·   Local example. Make a copy to edit it."
        elif d.readonly:
            description = "Read only   ·   " + d.path.name
        elif d.graph:
            diagram = self.canvas.diagram
            delivered = any(b.kind == "paste" and b.name in diagram.needed() for b in diagram.boxes)
            effect = "Requests paste" if delivered else "No paste here"
            description = f"{len(diagram.boxes)} nodes   ·   {sum(len(b.wires) for b in diagram.boxes)} wires   ·   {effect}"
            if not diagram.outputs:
                description = "Choose Return on a node to make it an output."
        else:
            description = "Edits here change every graph that uses this file." if not pending else "New file"
        self.description = description
        self.context.setToolTip(description)
        self.elide()

    def elide(self):
        if hasattr(self, "full_title"):
            for widget, title in ((self.heading, self.full_title), (self.context, self.description)):
                widget.setText(widget.fontMetrics().elidedText(title, Qt.ElideMiddle, max(widget.width(), 40)))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        QTimer.singleShot(0, self, self.elide)

    def shown(self):
        super().shown()
        QTimer.singleShot(0, self, self.elide)
        if self.doc.graph:
            QTimer.singleShot(0, self.canvas, self.canvas.fit)

    def render(self):
        d = self.doc
        self.opening = True
        try:
            self.bench.reset()
            if d.graph:
                self.last_graph = d
                self.workspace.setCurrentWidget(self.page)
                self.canvas.show_diagram(syntax.read(d.source).diagram, d.positions, d.focus)
                self.initial = self.canvas
            else:
                if self.source is None:
                    from .graph_code import Source
                    self.source = Source(self)
                    self.source.action.connect(self.source_action)
                    self.workspace.addWidget(self.source)
                self.source.show_doc(d)
                self.workspace.setCurrentWidget(self.source)
                self.initial = self.source.code
        finally:
            self.opening = False
        self.status()
        self.initial.setFocus()
        QTimer.singleShot(0, self, self.elide)

    def flush(self, then):
        """Read pending Vim input before a save, a test or a navigation."""
        if self.busy:
            return
        current = self.doc
        if current is None or current.graph or current.readonly:
            self.safe(then)
            return
        self.busy = True

        def read(text):
            self.busy = False
            if self.departed or self.doc is not current:
                return
            if text is None:
                self.shell.warn("The editor caught up with the last keystroke. Try again.")
                return
            if text != current.source:
                current.edit(text)
            self.safe(then)
        self.source.code.read(read)

    def safe(self, fn):
        try:
            fn()
        except (OSError, RuntimeError, ValueError, RecursionError) as error:
            self.shell.warn(str(error))

    def show_mode(self, graph):
        self.status()
        if graph == self.doc.graph:
            return

        def show():
            if graph:
                try:
                    syntax.read(self.doc.source)
                except ValueError:
                    if self.last_graph and self.last_graph is not self.doc:
                        self.last_graph.graph = True
                        self.visit(self.last_graph)
                        return
                    raise
            self.doc.graph = graph
            self.render()
        self.flush(show)

    def selected(self, key):
        if not self.doc or not self.doc.graph:
            return
        self.doc.focus = key
        diagram = self.canvas.diagram
        self.inputs.select(diagram, key, self.doc.readonly)
        if isinstance(key, tuple):
            wire = diagram.names[key[0]].wires[key[1]]
            self.bench.inspect(wire.name, wire.port)
        else:
            self.bench.inspect(key)

    def moved(self):
        d = self.doc
        d.positions = self.canvas.positions()
        if d.readonly or d.pending:
            return
        path = self.layout_path(d)
        self.safe(lambda: files.save(path, json.dumps(d.positions, allow_nan=False)))

    def layout_path(self, doc):
        key = sha256(str(doc.path).encode()).hexdigest()[:32]
        return Path(self.session.state).parent / "studio-layouts" / (key + ".json")

    def read_positions(self, doc):
        try:
            raw = json.loads(self.layout_path(doc).read_text())
            if isinstance(raw, dict):
                doc.positions = {key: pair for key, pair in raw.items()
                                 if isinstance(pair, list) and len(pair) == 2
                                 and all(type(p) in (int, float) and math.isfinite(p) and abs(p) < 1e6 for p in pair)}
        except (OSError, ValueError, OverflowError, RecursionError):
            pass

    def arrange_nodes(self):
        self.canvas.show_diagram(self.canvas.diagram, focus=self.doc.focus)
        self.moved()
        if self.bench.reply:
            self.canvas.receipts_for(self.bench.reply["events"])

    def undo_edit(self, redo=False):
        if self.doc.graph:
            self.doc.undo(redo=redo)
            self.render()
        else:
            (self.source.code.redo if redo else self.source.code.undo)()

    def toggle(self):
        self.bench.setVisible(self.test.isChecked())
        if self.doc.graph:
            QTimer.singleShot(0, self.canvas, self.canvas.fit)

    def test_file(self):
        if self.test.isHidden():
            return
        self.test.setChecked(True)
        self.toggle()
        self.flush(lambda: self.try_doc(self.doc))

    def try_doc(self, doc):
        others = [d.path.name for d in self.docs.values() if d is not doc and d.dirty]
        if others and not self.confirm("Run with the saved versions of other files?",
                                       "This test includes the open draft. Other unsaved files include " +
                                       ", ".join(others[:4]) + "."):
            return
        if doc.graph:
            syntax.read(doc.source).diagram.validate(runnable=True)
        root = studio.EXAMPLES if doc.path.is_relative_to(studio.EXAMPLES) else self.root
        self.bench.run(root, doc.path, doc.source)

    def can_leave(self):
        if self.busy:
            self.shell.warn("Finishing a file operation.")
            return False
        dirty = [self.display_name(doc) for doc in self.docs.values() if doc.dirty or
                 (doc is self.doc and not doc.graph and not doc.readonly and self.source.code.text() != doc.source)]
        return not dirty or self.confirm("Discard unsaved edits?", "\n".join(dirty))

    def dispose(self):
        self.bench.stop()
        if self.source:
            self.source.code.dispose()
        super().dispose()
