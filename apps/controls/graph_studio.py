"""Studio has one running entry file and an editor that follows the selected node."""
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
from ...post.files import checked
from .graph_actions import Actions
from .graph_assist import Assist
from .graph_canvas import Canvas
from .graph_code import Source
from .graph_files import Sidebar
from .graph_inputs import Inputs
from .graph_new import Create
from .graph_reference import Reference
from .graph_run import Bench
from .launcher_apply import Owner
from .theme import Button, GOLD, MINT, MUTED, RED, SKY, box, label, line, note


class Studio(Actions, Owner):
    title = "Studio   /   Post-processors"
    width_hint = 1570
    height_hint = 986
    hint = "Ctrl Shift N   New post-processor       Ctrl S   Save       Ctrl ↵   Run       F12   Definition"

    def __init__(self, shell, name=None, *, new=False):
        super().__init__(shell)
        self.home.ensure_presets()
        self.root = self.home.presets
        self.docs, self.trail = {}, []
        self.doc = self.last_graph = None
        self.busy = self.opening = False
        self.active = self.home.preset()
        self.mode = "split"
        self.source_paths = []
        self.drawing_error = ""
        self.draft_key = None
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.setStyleSheet("""
            QDialog, QInputDialog, QMessageBox {background:#171e29; color:#edeff6;}
            QSplitter::handle {background:transparent;}
            QSplitter::handle:hover {background:#38465b; border-radius:3px;}
            QWidget#desk QPushButton {padding:5px 8px;}
        """)
        self.side = QSplitter(Qt.Horizontal)
        self.side.setHandleWidth(12)
        self.side.setChildrenCollapsible(False)
        self.body.addWidget(self.side, 1)
        self.reference = Reference()
        self.sidebar = Sidebar(self, self.reference)
        self.left = QStackedWidget()
        self.left.addWidget(self.sidebar)
        self.side.addWidget(self.left)
        self.book = QStackedWidget()
        self.side.addWidget(self.book)
        self.desk = desk = QWidget()
        desk.setObjectName("desk")
        self.book.addWidget(desk)
        self.creator = Create(self)
        self.book.addWidget(self.creator)
        self.steps = QWidget()
        summary = box(self.steps, vertical=True, gap=15, margin=24)
        self.step_name = label("", 22, weight=600, wrap=True)
        self.step_info = note("")
        self.existing = Button("Edit recording steps", lambda: self.edit_named(self.step_name.text()), "primary")
        summary.addStretch()
        summary.addWidget(self.step_name)
        summary.addWidget(self.step_info)
        summary.addLayout(line(self.existing, None))
        summary.addStretch()
        self.book.addWidget(self.steps)
        self.side.setSizes([239, 1170])
        self.side.setStretchFactor(0, 0)
        self.side.setStretchFactor(1, 1)
        content = box(desk, vertical=True, gap=7)

        self.prev = Button("‹", self.previous, name="Previous file")
        self.prev.setToolTip("Return to the previous file or graph")
        self.tabs = Button("▾", self.tabs_menu, name="Open files and drafts")
        self.tabs.setToolTip("Open files and drafts")
        self.heading = label("", 18, weight=600)
        self.heading.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.heading.setMinimumWidth(38)
        self.tag = label("", 13, MINT, 500)
        self.save_button = Button("Save", self.save)
        self.apply_button = Button("Apply", self.apply, "primary", name="Apply post-processor")
        self.assist_button = Button("Assist", self.toggle_assist, name="Draft changes with a model")
        self.assist_button.setCheckable(True)
        self.assist_button.setToolTip("Ask a model to edit this file or the whole graph")
        self.file_menu = Button("•••", self.document_menu, name="Document actions")
        content.addLayout(line(self.prev, self.tabs, (self.heading, 1), self.tag, self.save_button,
                               self.apply_button, self.file_menu, gap=7))

        self.graph_tab = Button("Graph", lambda: self.layout_mode("graph"))
        self.split_tab = Button("Split", lambda: self.layout_mode("split"), name="Graph and source")
        self.code_tab = Button("Source", lambda: self.layout_mode("source"))
        self.add = Button("+ Node", self.add_menu, name="Add a node")
        self.make = Button("Make graph…", lambda: self.file_action("make", self.doc.path))
        self.undo = Button("↶", self.undo_edit, name="Undo graph change")
        self.redo = Button("↷", lambda: self.undo_edit(True), name="Redo graph change")
        self.undo.setToolTip("Undo graph change")
        self.redo.setToolTip("Redo graph change")
        self.view = Button("Layout ▾", self.layout_menu, name="Graph layout")
        self.view.setToolTip("Fit the graph or arrange branches")
        self.test = Button("Test panel", self.toggle)
        for button in (self.graph_tab, self.code_tab, self.split_tab, self.test):
            button.setCheckable(True)
        self.test.setChecked(True)
        self.context = label("", 13, MUTED)
        self.context.setMinimumWidth(1)
        self.context.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        content.addLayout(line(self.graph_tab, self.code_tab, self.split_tab, self.view, (self.context, 1),
                               self.make, self.undo, self.redo, self.add, self.assist_button, self.test, gap=5))

        self.vertical = QSplitter(Qt.Vertical)
        self.vertical.setHandleWidth(9)
        self.vertical.setChildrenCollapsible(False)
        content.addWidget(self.vertical, 1)
        self.workspace = QSplitter(Qt.Vertical)
        self.workspace.setChildrenCollapsible(False)
        self.workspace.setHandleWidth(9)
        self.vertical.addWidget(self.workspace)
        self.page = QWidget()
        layout = box(self.page, vertical=True, gap=5)
        self.canvas = Canvas()
        self.canvas.setMinimumSize(160, 112)
        self.inputs = Inputs()
        layout.addWidget(self.canvas, 1)
        layout.addWidget(self.inputs)
        self.workspace.addWidget(self.page)
        self.source = Source(self)
        self.workspace.addWidget(self.source)
        self.workspace.setSizes([225, 245])
        self.bench = Bench(self)
        self.vertical.addWidget(self.bench)
        self.assist = Assist(self)
        self.assist.hide()
        self.vertical.addWidget(self.assist)
        self.vertical.setSizes([525, 153, 153])
        self.vertical.setStretchFactor(0, 1)
        self.vertical.setStretchFactor(1, 0)

        self.sidebar.action.connect(self.file_action)
        self.reference.definition.connect(lambda key: self.file_action("definition", key))
        self.reference.insert.connect(self.insert)
        self.bench.execute.connect(self.test_file)
        self.bench.results.connect(self.refresh_receipts)
        self.canvas.picked.connect(self.selected)
        self.canvas.action.connect(self.diagram_action)
        self.canvas.layout_changed.connect(self.moved)
        self.inputs.action.connect(self.diagram_action)
        self.source.action.connect(self.source_action)
        self.session.saved.connect(self.active_changed)
        self.redraw = QTimer(self, singleShot=True, interval=170)
        self.redraw.timeout.connect(self.sync_diagram)
        self.follow = QTimer(self, singleShot=True, interval=0)
        self.follow.timeout.connect(self.follow_selection)
        self.side.splitterMoved.connect(self.arrange_panes)
        for key, callback in (("Ctrl+S", self.save), ("Ctrl+Return", self.enter), ("F5", self.test_file),
                              # Ctrl+N is Vim completion in the editor. Keep it elsewhere.
                              ("Ctrl+Shift+N", self.new_processor), ("Ctrl+N", self.new_processor),
                              ("F12", self.definition), ("Ctrl+Shift+S", self.save_as),
                              ("Ctrl+Z", self.undo_edit), ("Ctrl+Shift+Z", lambda: self.undo_edit(True))):
            shortcut = QShortcut(QKeySequence(key), self.page if "Z" in key else self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(callback)
        self.refresh()
        if new or not (name or self.active):
            self.create_processor()
        else:
            self.open_processor(name or self.active)

    def new_processor(self):
        if self.book.currentWidget() is self.assist.reader:
            return
        if self.creating():
            self.creator.name.setFocus()
        else:
            self.file_action("new", "graph")

    def creating(self):
        return self.book.currentWidget() is self.creator

    def editing(self):
        return self.book.currentWidget() is self.desk and bool(self.doc)

    def refresh(self):
        self.draft_key = None
        self.items = library.entries(self.root)
        try:
            active = studio.direct_file(self.root, self.active) if self.active else None
        except (OSError, ValueError):
            active = None
        self.sidebar.fill(self.items, active)

    def active_changed(self):
        if not self.departed:
            self.active = self.home.preset()
            self.refresh()
            self.status()

    def find(self):
        if self.book.currentWidget() is self.assist.reader:
            self.assist.reader.files.setFocus()
        else:
            self.sidebar.find()

    def load(self, name):
        """A change to the recording steps may have replaced the single entry."""
        self.docs = {path: doc for path, doc in self.docs.items() if doc.dirty or doc.pending}
        self.doc = self.last_graph = None
        self.trail.clear()
        self.open_processor(name)

    def open_processor(self, name):
        try:
            doc = studio.from_processor(self.root, name)
        except (OSError, ValueError) as exc:
            self.step_name.setText(name)
            self.step_info.setText(f"{exc}\n\nOpen individual files on the left or edit the recording steps.")
            self.book.setCurrentWidget(self.steps)
            self.sidebar.create.show()
            self.sidebar.reveal(self.root / name)
            self.initial = self.existing
            return
        self.visit(doc)

    def visit(self, doc, *, remember=True):
        if doc.path in self.docs:
            known = self.docs[doc.path]
            if doc.owner:
                known.owner = doc.owner
            doc = known
        if self.doc is not doc and self.doc and remember and not (self.doc.pending and not self.doc.dirty):
            self.trail = [*self.trail[-60:], self.doc.path]
        if doc.path not in self.docs and doc.graph:
            self.read_positions(doc)
        self.book.setCurrentWidget(self.desk)
        self.sidebar.create.show()
        self.docs[doc.path] = doc
        self.doc = doc
        self.mode = "split"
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
            if doc.pending and doc is not self.doc and not doc.dirty:
                continue
            item = menu.addAction(("●   " if doc.dirty else "") + self.display_name(doc))
            item.setEnabled(doc is not self.doc)
            item.triggered.connect(lambda _, d=doc: self.flush(lambda: self.visit(d)))
        self.popup(menu, self.tabs)

    def display_name(self, doc):
        if doc.path.is_relative_to(self.root):
            return str(doc.path.relative_to(self.root))
        return doc.path.name

    def status(self):
        d = self.doc
        if not d or self.opening:
            return
        example = d.path.is_relative_to(studio.EXAMPLES)
        active = d.owner and d.owner == self.active
        changed = [other for other in self.docs.values() if other.dirty]
        self.full_title = self.display_name(d) if not d.pending or d.dirty else "New post-processor"
        self.heading.setToolTip(str(d.path) if not d.pending else "Save to choose a filename")
        self.prev.setEnabled(bool(self.trail))
        self.prev.setVisible(bool(self.trail))
        self.tabs.setVisible(len(self.docs) > 1)
        self.tabs.setText("● ▾" if any(item.path not in self.source_paths for item in changed) else "▾")
        # Links to the first modified file are stable while typing inside it.
        # Recompute on a change of entry, reload, or change of the modified set.
        key = (id(d), *(id(item) for item in changed))
        if self.draft_key != key:
            self.related_draft = d.dirty or bool(changed and len(studio.related(self.root, d, self.docs)) > 1)
            self.draft_key = key
        current = self.related_draft
        self.tag.setText("Example" if example else "Read only" if d.readonly else
                         "In use · edited" if active and current else "Unsaved" if current else
                         "In use" if active else "Draft" if d.pending else "Saved")
        self.tag.setStyleSheet("color:" + (GOLD if current or d.pending else MINT if active else SKY))
        self.save_button.setText("Make a copy" if example else "Save as…" if d.pending else "Save")
        self.save_button.setAccessibleName(self.save_button.text())
        self.save_button.setEnabled(not self.busy and (example or not d.readonly and (current or d.pending)))
        self.save_button.setVisible(bool(example or current or d.pending))
        self.save_button.setToolTip("Save this file and its edited dependencies   Ctrl+S")
        self.apply_button.setVisible(bool(d.owner) and not d.readonly)
        self.apply_button.setEnabled(bool(d.owner and not active and not current and not self.busy))
        self.apply_button.setToolTip("Already in use" if active else "Save edits before applying" if current
                                    else "Select for dictation")
        draw = self.has_route()
        graph = d.graph
        for button, key in ((self.graph_tab, "graph"), (self.split_tab, "split"), (self.code_tab, "source")):
            button.setVisible(draw)
            button.setChecked(self.mode == key)
        self.make.setVisible(not graph and d.python and not d.readonly and self.callable)
        self.make.setToolTip("Create a new .post.py file that calls this function.")
        self.undo.setEnabled(bool(d.past))
        self.redo.setEnabled(bool(d.future))
        editable = graph and self.mode != "source" and not d.readonly
        self.add.setVisible(editable)
        self.undo.setVisible(editable and bool(d.past))
        self.redo.setVisible(editable and bool(d.future))
        self.add.setEnabled(not self.drawing_error)
        self.view.setVisible(graph and self.mode != "source")
        self.view.setEnabled(not self.drawing_error)
        python = d.python and (graph or self.callable) and (not d.readonly or example)
        self.test.setVisible(python)
        self.assist_button.setVisible(not d.readonly or bool(self.assist.proposal or self.assist.task))
        self.assist_button.setEnabled(not self.busy)
        using_assist = self.assist_button.isChecked() and not self.assist_button.isHidden()
        self.assist.setVisible(using_assist)
        if using_assist:
            self.assist.set_target()
        self.bench.setVisible(python and self.test.isChecked() and not using_assist)
        self.bench.go.setEnabled(python and not self.drawing_error)
        if self.drawing_error:
            description = self.drawing_error
        elif example:
            description = "Local example"
        elif d.readonly:
            description = "Read only"
        elif graph:
            diagram = self.canvas.diagram
            description = "Named returns" if diagram.outputs else "All branches run"
        elif not d.python:
            description = "Text file"
        elif d.owner:
            description = "Runs this file directly" if self.callable else "Standalone script"
        else:
            description = "Python function" if self.callable else "Python file"
        self.description = description
        self.context.setToolTip(description)
        self.context.setStyleSheet("color:" + (RED if self.drawing_error else MUTED))
        self.elide()

    def elide(self):
        if hasattr(self, "full_title"):
            for widget, title in ((self.heading, self.full_title), (self.context, self.description)):
                widget.setText(widget.fontMetrics().elidedText(title, Qt.ElideMiddle, max(widget.width(), 1)))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        QTimer.singleShot(0, self, self.arrange_panes)

    def arrange_panes(self):
        self.elide()
        across = self.workspace.width() >= 980
        orientation = Qt.Horizontal if across else Qt.Vertical
        if self.workspace.orientation() != orientation:
            self.workspace.setOrientation(orientation)
            self.workspace.setSizes([515, 615] if across else [225, 245])

    def shown(self):
        super().shown()
        QTimer.singleShot(0, self, self.arrange_panes)

    def has_route(self):
        return self.doc.graph or bool(self.doc.owner and self.doc.python and
                                      not self.doc.path.name.endswith(".post.py"))

    def layout_menu(self):
        menu = QMenu(self)
        menu.addAction("Fit graph", self.canvas.fit)
        menu.addAction("Arrange nodes", self.arrange_nodes)
        self.popup(menu, self.view)

    def layout_mode(self, mode):
        if mode == "graph" and self.drawing_error:
            self.shell.warn(self.drawing_error)
            mode = "split"
        self.mode = mode if self.has_route() else "source"
        self.page.setVisible(self.mode != "source" and not self.drawing_error)
        self.source.setVisible(self.mode != "graph")
        self.initial = self.source.code if self.page.isHidden() else self.canvas
        self.status()
        QTimer.singleShot(0, self, self.arrange_panes)

    def render(self):
        d = self.doc
        self.follow.stop()
        self.redraw.stop()
        self.opening = True
        self.drawing_error = ""
        self.callable = d.python and studio.callable_source(d.source)
        try:
            self.bench.reset()
            self.inputs.setVisible(d.graph)
            self.canvas.editable = d.graph and not d.readonly
            if d.graph:
                self.last_graph = d
                self.sync_diagram(force=True)
            elif self.has_route():
                # This is a picture of the recorder's fixed input and delivery, never a draft.
                diagram, key = studio.insert(syntax.read(studio.initial()).diagram, d.path.name, "said")
                self.canvas.show_diagram(diagram, focus=key)
        finally:
            self.opening = False
        self.display_selection()
        self.layout_mode(self.mode)
        self.initial.setFocus()

    def buffer(self, path):
        example = path.is_relative_to(studio.EXAMPLES)
        root = studio.EXAMPLES if example else self.root
        path = checked(root, path, exists=not (path in self.docs and self.docs[path].pending))
        cached = self.docs.get(path)
        if cached is None or cached is not self.doc and cached.outdated:
            if cached:
                self.bench.reset()
            doc = studio.open_file(root, path, readonly=example)
            if not example:
                doc.owner = studio.owner_of(root, path)
            self.docs[path] = doc
            if doc.graph:
                self.read_positions(doc)
        return self.docs[path]

    def display_selection(self, preferred=None, *, follow_binding=True):
        """Point the same editor at the entry, a node or one of its prompt files."""
        d = self.doc
        primary = d
        if d.graph and not self.drawing_error:
            key = self.canvas.selected_key()
            node = self.canvas.diagram.names.get(key)
            if node and node.path:
                try:
                    primary = self.buffer(self.node_path(node))
                except (ValueError, OSError) as error:
                    self.shell.warn(f"Cannot open {node.path} · {error}")
        paths = list(dict.fromkeys((d.path, primary.path)))
        root = studio.EXAMPLES if d.path.is_relative_to(studio.EXAMPLES) else self.root
        if not primary.graph and primary.python:
            for path in studio.linked_paths(primary):
                if path.suffix in (".md", ".txt") and path not in paths and path.is_relative_to(root):
                    paths.append(path)
        current = primary
        if preferred is not None and preferred != primary.path:
            try:
                current = d if preferred == d.path else self.buffer(preferred)
                if current.path not in paths:
                    paths.append(current.path)
            except (ValueError, OSError) as exc:
                self.shell.warn(str(exc))
        self.source_paths = paths
        if self.source.doc is not current or self.source.code.text() != current.source:
            self.source.show_doc(current)
        self.source.files(paths, current.path)
        if follow_binding and current is d and d.graph and not self.drawing_error and d.focus:
            self.source.show_binding(d.focus[0] if isinstance(d.focus, tuple) else d.focus)
        if self.sidebar.path() != current.path:
            self.sidebar.reveal(current.path)
        self.status()

    def sync_editor(self, text):
        doc = self.source.doc
        if doc is None or doc.readonly or doc.source == text:
            return
        doc.edit(text, focus=doc.focus)
        self.bench.reset()
        if doc is self.doc:
            if doc.graph:
                self.redraw.start()
            else:
                self.callable = doc.python and studio.callable_source(text)
        self.source.files(self.source_paths, doc.path)
        self.status()

    def sync_diagram(self, *, force=False):
        self.redraw.stop()
        d = self.doc
        if not d.graph:
            return
        try:
            diagram = syntax.read(d.source).diagram
        except (ValueError, RecursionError) as error:
            self.drawing_error = ("A function alone won’t paste. Edit a node’s .py file or save a separate copy."
                                  if studio.callable_source(d.source) else str(error))
            self.follow.stop()
            self.page.hide()
            self.source.show()
            self.shell.warn("Graph paused · " + self.drawing_error)
        else:
            redraw = force or self.drawing_error or diagram != self.canvas.diagram
            self.drawing_error = ""
            self.page.setVisible(self.mode != "source")
            if redraw:
                if force and d.focus is None:
                    d.focus = next((n.name for n in diagram.boxes if n.path), None)
                was_opening, self.opening = self.opening, True
                try:
                    self.canvas.show_diagram(diagram, d.positions, d.focus)
                finally:
                    self.opening = was_opening
                if not was_opening:
                    self.display_selection(d.path, follow_binding=False)
        self.status()

    def flush(self, then):
        """Allow Neovim to report the last keystroke before changing editor contents."""
        if self.busy:
            return
        current = self.source.doc
        if current is None or current.readonly:
            self.safe(then)
            return

        def read(text):
            if self.departed or self.source.doc is not current or self.busy:
                return
            if text is None:
                self.shell.warn("The editor caught up with the last keystroke. Try again.")
                return
            self.sync_editor(text)
            if self.redraw.isActive():
                self.sync_diagram()
            self.safe(then)
        self.source.code.read(read)

    def safe(self, fn):
        try:
            fn()
        except (OSError, RuntimeError, ValueError, RecursionError) as error:
            self.shell.warn(str(error))

    def selected(self, key):
        if not self.doc or not self.has_route():
            return
        diagram = self.canvas.diagram
        if self.doc.graph:
            self.doc.focus = key
            self.inputs.select(diagram, key, self.doc.readonly)
        if isinstance(key, tuple):
            wire = diagram.names[key[0]].wires[key[1]]
            self.bench.inspect(wire.name, wire.port)
        else:
            self.bench.inspect(key)
        if not self.opening:
            self.follow.start()

    def follow_selection(self):
        self.flush(self.display_selection)

    def moved(self):
        d = self.doc
        if not d.graph:
            return
        d.positions = self.canvas.positions()
        self.store_layout(d)

    def store_layout(self, doc):
        if doc.readonly or doc.pending:
            return
        path = self.layout_path(doc)
        if doc.positions or path.exists():
            self.safe(lambda: files.save(path, json.dumps(doc.positions, allow_nan=False)))

    def layout_path(self, doc):
        key = sha256(str(doc.path).encode()).hexdigest()[:32]
        return Path(self.session.state).parent / "studio-layouts" / (key + ".json")

    def read_positions(self, doc):
        try:
            raw = json.loads(self.layout_path(doc).read_text())
            if isinstance(raw, dict):
                doc.positions = {key: tuple(pair) for key, pair in raw.items()
                                 if isinstance(pair, list) and len(pair) == 2
                                 and all(type(p) in (int, float) and math.isfinite(p) and abs(p) < 1e6 for p in pair)}
                # Earlier versions stored even the automatic positions on Save.
                if doc.positions and doc.positions == self.canvas.layout_for(syntax.read(doc.source).diagram):
                    doc.positions.clear()
        except (OSError, ValueError, OverflowError, RecursionError):
            pass

    def arrange_nodes(self):
        self.canvas.show_diagram(self.canvas.diagram, focus=self.doc.focus)
        self.doc.positions = {}
        self.store_layout(self.doc)
        self.refresh_receipts()

    def undo_edit(self, redo=False):
        def change():
            if self.doc.graph:
                self.doc.undo(redo=redo)
                self.render()
        self.flush(change)

    def refresh_receipts(self):
        reply = self.bench.reply
        self.canvas.receipts_for(reply["events"] if reply and self.test.isChecked() else ())

    def toggle_assist(self):
        if self.assist_button.isChecked():
            self.test.setChecked(False)
            self.status()
            self.assist.input.setFocus()
        else:
            self.status()
        self.refresh_receipts()

    def toggle(self):
        if self.test.isChecked():
            self.assist_button.setChecked(False)
            self.assist.hide()
        self.bench.setVisible(self.test.isChecked())
        self.refresh_receipts()

    def enter(self):
        if self.assist.isVisible() and self.assist.isAncestorOf(self.focusWidget()):
            if not self.assist.task:
                action = self.assist.review if self.assist.proposal else self.assist.preview
                action.click()
            return
        self.test_file()

    def test_file(self):
        if not self.editing() or self.test.isHidden():
            return
        self.test.setChecked(True)
        self.toggle()
        self.flush(lambda: self.try_doc(self.doc))

    def try_doc(self, doc):
        if doc.graph:
            syntax.read(doc.source).diagram.validate(runnable=True)
        root = studio.EXAMPLES if doc.path.is_relative_to(studio.EXAMPLES) else self.root
        linked = {d.path: d.source for d in studio.related(root, doc, self.docs, testing=True)[1:]}
        self.bench.run(root, doc.path, doc.source, linked)

    def can_leave(self):
        if self.book.currentWidget() is self.assist.reader:
            self.assist.back()
            return False
        if self.creating() and self.doc:
            self.cancel_create()
            return False
        if self.busy:
            self.shell.warn("Finishing a file operation.")
            return False
        dirty = [self.display_name(doc) for doc in self.docs.values() if doc.dirty or
                 (doc is self.source.doc and not doc.readonly and self.source.code.text() != doc.source)]
        return not dirty or self.confirm("Discard unsaved edits?", "\n".join(dirty))

    def dispose(self):
        self.follow.stop()
        self.redraw.stop()
        self.bench.stop()
        self.assist.stop()
        self.source.code.dispose()
        super().dispose()
