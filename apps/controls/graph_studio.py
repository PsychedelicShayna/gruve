"""Studio: one folder is one post-processor, and one selection drives the whole screen.

The tree row, the graph node and the code tab are three views of the same selection. The left
column chooses what to work on (Files), explains the library (Docs) or drafts changes (Chat).
The right side is one stack: the graph, its inspector bar, the code with one tab per file, and
the test bar.
"""
from __future__ import annotations

from hashlib import sha256
import json
import math
import os
from pathlib import Path

from PySide6.QtCore import QEvent, QFileSystemWatcher, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QKeySequence, QPainter, QShortcut
from PySide6.QtWidgets import (
    QApplication, QFrame, QSplitter, QSplitterHandle, QStackedWidget, QToolTip, QWidget,
)

from ...core import files
from ...nodes import redraw
from ...post import author, library, studio, syntax
from ...post import files as post_files
from ...post.files import checked, is_graph
from ...service.settings import mark
from ...shape.filters import chain
from .graph_actions import Actions
from .graph_canvas import Canvas, Stage
from .graph_chat import Chat
from .graph_code import Source
from .graph_files import EDITABLE, NARROW, WIDTH, Sidebar, rank
from .graph_inputs import Inputs
from .graph_new import Create
from .graph_reference import Reference
from .graph_run import Bench
from .launcher_apply import Owner
from .visual_studio import KEYS as DRAWN_KEYS
from .visual_studio import Drawn
from .theme import GLYPHS, GOLD, INK, MINT, MUTED, VIOLET, Button, Elided, Segmented, box, font, label, line

MODES = (("graph", "Graph"), ("both", "Both"), ("code", "Code"))
SHARE = (42, 58)  # Graph and code, in percent of their common height.
CHAT = .5         # The chat column's part of the window when Chat opens.
CHAT_LEAST = 360  # Narrower than this, the composer can no longer show its controls whole.
GAP = "     "
# The footer names the keys of whatever has the focus, so it never promises a key that does something else.
KEYS = {
    "chat": ("Enter  Send", "Shift+Enter  New line", "Esc  Stop a request"),
    "test": ("Enter  Run test", "Ctrl+S  Save", "Esc  Back"),
    "new": ("Enter  Create and open", "Esc  Cancel"),
    "review": ("Enter  Use as draft", "Esc  Back to chat"),
    "request": ("Enter  Send", "Esc  Back to chat"),
    "other": ("Ctrl+K  Find file", "Alt+1 2 3  Files, Docs, Chat", "Ctrl+Shift+N  New"),
}
USE = 159         # The last header slot keeps this width whatever it says, so nothing beside it moves.
STYLE = """
QDialog, QInputDialog, QMessageBox {background:#171e29; color:#edeff6;}
QFrame#work {background:#19212d; border:1px solid #303e51; border-radius:10px;}
QPushButton#inuse, QPushButton#inuse:disabled {color:#82e6c1; background:transparent; border:1px solid #4b9682;}
QPushButton#saved:disabled {color:#77859a; background:#1c2431; border-color:#2b3442;}
"""


class Handle(QSplitterHandle):
    """A wide bar with a grip that lights up under the pointer. Double-click resets the split."""

    def __init__(self, orientation, parent):
        super().__init__(orientation, parent)
        self.hot = False
        self.setToolTip("Drag to resize. Double-click to reset.")

    def enterEvent(self, event):
        self.hot = True
        self.update()

    def leaveEvent(self, event):
        self.hot = False
        self.update()

    def mouseDoubleClickEvent(self, event):
        self.splitter().reset.emit()

    def paintEvent(self, event):
        with QPainter(self) as painter:
            painter.setRenderHint(QPainter.Antialiasing)
            area = self.rect()
            across = self.orientation() == Qt.Vertical  # A vertical splitter has a horizontal bar.
            if self.splitter().solid:
                painter.fillRect(area, QColor("#2b3a4d" if self.hot else "#222c3a"))
            elif self.hot:
                painter.setPen(Qt.NoPen)
                painter.setBrush(QColor("#243242"))
                painter.drawRoundedRect(area.adjusted(1, 1, -1, -1), 4, 4)
            painter.setPen(Qt.NoPen)
            painter.setBrush(QColor(MINT if self.hot else "#4a5a70"))
            centre = area.center()
            if across:
                painter.drawRoundedRect(centre.x() - 22, centre.y() - 1, 44, 3, 1.5, 1.5)
            else:
                painter.drawRoundedRect(centre.x() - 1, centre.y() - 22, 3, 44, 1.5, 1.5)


class Bar(QWidget):
    resized = Signal()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.resized.emit()


class Split(QSplitter):
    reset = Signal()

    def __init__(self, orientation, width, *, solid=False):
        super().__init__(orientation)
        self.solid = solid
        self.setHandleWidth(width)
        self.setChildrenCollapsible(False)

    def createHandle(self):
        return Handle(self.orientation(), self)


class Studio(Drawn, Actions, Owner):
    title = "Studio / Post-processors"
    width_hint = 1570
    height_hint = 986
    resizable = True
    panels = True
    hint = GAP.join(KEYS["other"])

    def __init__(self, shell, name=None, *, new=False):
        super().__init__(shell)
        self.home.ensure_presets()
        self.root = self.home.presets
        self.docs, self.trail, self.items, self.lives, self.recipes = {}, [], (), {}, {}
        self.doc = None
        self.busy = self.opening = False
        self.active = self.home.preset()
        self.mode = "both"
        self.source_paths = []
        self.drawing_error = ""
        self.draft_key = None
        self.unsaved = []
        self.callable = False
        self.layouts = {}  # The split positions of each left tab, for this session.
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.setStyleSheet(STYLE)
        QToolTip.setFont(font(12))  # Tooltips are windows of their own and would use the system's face.
        self.side = Split(Qt.Horizontal, 12)
        self.side.reset.connect(lambda: self.arrange_columns(reset=True))
        self.body.addWidget(self.side, 1)
        self.left = QStackedWidget()
        self.left.setMinimumWidth(NARROW)
        self.side.addWidget(self.left)
        self.left.setVisible(not (self.home.root / "studio-hide-left").exists())
        self.book = QStackedWidget()
        self.book.setMinimumWidth(380)
        self.side.addWidget(self.book)
        self.side.setStretchFactor(0, 0)
        self.side.setStretchFactor(1, 1)
        self.book.currentChanged.connect(lambda _: self.panels_changed())
        self.desk = desk = QWidget()
        self.book.addWidget(desk)
        self.creator = Create(self)
        self.book.addWidget(self.creator)
        self.blank = QWidget()
        frame = QFrame()
        frame.setObjectName("work")
        outer = box(self.blank, vertical=True, gap=7)
        outer.addSpacing(38 + 7)  # The header row of an open post-processor, so the panel edges line up.
        outer.addWidget(frame, 1)
        empty = box(frame, vertical=True, gap=12, margin=24)
        self.blank_name = label("", 18, weight=700, wrap=True)
        self.blank_name.setAlignment(Qt.AlignCenter)
        self.blank_info = label("", 13, MUTED, wrap=True)
        self.blank_info.setAlignment(Qt.AlignCenter)
        self.reopen = Button("", lambda: self.open_processor(self.active), "primary")
        self.fresh = Button("New post-processor…", self.new_processor)
        self.steps = Button("Edit recording steps", lambda: self.edit_named(self.blank_name.text()))
        # For a folder that holds nothing to edit: the two things that can be done with it.
        self.noted = None
        self.furnish = Button("Add a function…", lambda: self.flush(
            lambda: self.new_file("function", folder=self.noted)), "primary")
        self.bin = Button("Move to Trash", lambda: self.flush(
            lambda: self.trash((self.sidebar.tree.items[self.noted],))))
        for button in (self.reopen, self.fresh, self.steps, self.furnish, self.bin):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        empty.addStretch(2)
        empty.addWidget(self.blank_name)
        empty.addWidget(self.blank_info)
        empty.addSpacing(4)
        empty.addLayout(line(None, self.reopen, self.fresh, self.steps, self.furnish, self.bin, None))
        empty.addStretch(3)
        self.book.addWidget(self.blank)
        content = box(desk, vertical=True, gap=7)

        # One header row: what is open, then the view, Save and Use, always in that order and place.
        self.icon = label(GLYPHS["graph"], 15, VIOLET)
        self.heading = Elided("", 16, INK, 700)  # The name is the last thing in the header to lose letters.
        self.heading.least = 40
        self.remark = Elided("", 12, MUTED, mode=Qt.ElideRight)  # Why this folder has no graph, said quietly.
        self.remark.least = 0
        self.offer = Button("", None, "link")  # The one step that fits what is open: back, or into a folder.
        self.offer.clicked.connect(lambda: self.offered())
        self.offer.setFont(font(12, 500))
        self.offer.setFixedHeight(26)
        self.tag = label("", 12, GOLD, 500)
        self.view = Segmented(MODES, "View")
        self.view.setFixedSize(204, 30)
        self.view.chosen.connect(self.layout_mode)
        self.save_button = Button("Saved", self.save, "saved", name="Save")
        self.save_button.setFixedSize(84, 30)
        self.use_button = Button("Use for dictation", self.apply, "primary", name="Use for dictation")
        self.use_button.setFixedSize(USE, 30)
        self.apply_button = self.use_button  # The name that the launcher's tests know this button by.
        for button in (self.save_button, self.use_button):
            button.setFont(font(13, 600))
        for widget in (self.view, self.save_button, self.use_button):  # An empty slot is kept, not closed up.
            policy = widget.sizePolicy()
            policy.setRetainSizeWhenHidden(True)
            widget.setSizePolicy(policy)
        self.name_row = QWidget()
        words = box(self.name_row, gap=10)
        words.addWidget(self.heading)
        words.addWidget(self.remark)
        words.addWidget(self.offer)
        words.addStretch(1)
        header = line(self.icon, (self.name_row, 1), self.tag, self.view, self.save_button, self.use_button,
                      gap=10)
        header.setContentsMargins(4, 0, 0, 0)
        self.top = holder = Bar()
        holder.resized.connect(self.fit_header)
        holder.setLayout(header)
        holder.setFixedHeight(38)
        content.addWidget(holder)

        self.work = QFrame()
        self.work.setObjectName("work")
        content.addWidget(self.work, 1)
        stack = box(self.work, vertical=True, gap=0, margin=1)
        self.vertical = Split(Qt.Vertical, 9, solid=True)
        self.vertical.reset.connect(lambda: self.arrange_rows(reset=True))
        stack.addWidget(self.vertical, 1)
        self.page = QWidget()
        above = box(self.page, vertical=True, gap=0)
        self.canvas = Canvas()
        self.canvas.reader = self.declared
        self.stage = Stage(self.canvas)
        self.inputs = Inputs(self.is_nested)
        above.addWidget(self.stage, 1)
        above.addWidget(self.inputs)
        self.vertical.addWidget(self.page)
        self.source = Source(self)
        self.source.code.set_font_size(14)
        self.source.setMinimumHeight(120)
        self.vertical.addWidget(self.source)
        self.bench = Bench(self)
        stack.addWidget(self.bench)
        self.pile = stack

        self.reference = Reference()
        self.chat = Chat(self)
        self.sidebar = Sidebar(self, self.reference, self.chat)
        self.left.insertWidget(0, self.sidebar)
        self.left.setCurrentWidget(self.sidebar)

        self.sidebar.action.connect(self.sidebar_action)
        self.sidebar.switched.connect(self.tab_changed)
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
        # Something else may write the library: a voice assistant, a terminal, another window.
        self.watch = QFileSystemWatcher(self)
        self.settle = QTimer(self, singleShot=True, interval=400)
        self.settle.timeout.connect(self.disk_changed)
        self.watch.directoryChanged.connect(lambda _: self.settle.start())
        self.watch.fileChanged.connect(lambda _: self.settle.start())
        tree, canvas = self.sidebar.tree, self.canvas
        for key, callback, scope in (
                ("Ctrl+S", self.either("save", self.save), self), ("Ctrl+Return", self.either("run", self.enter), self),
                ("F5", self.either("run", self.test_file), self),
                # Ctrl+N is Vim completion in the editor. Keep it elsewhere.
                ("Ctrl+Shift+N", self.new_processor, self), ("Ctrl+N", self.new_processor, self),
                ("F12", self.definition, self),
                ("Ctrl+Z", self.undo_edit, self.page), ("Ctrl+Shift+Z", lambda: self.undo_edit(True), self.page),
                ("Alt+1", lambda: self.left_tab("files"), self), ("Alt+2", lambda: self.left_tab("docs"), self),
                ("Alt+3", lambda: self.left_tab("chat"), self),
                ("Alt+4", lambda: self.drawing_open() and self.left_tab("nodes"), self),
                ("Ctrl+B", lambda: self.shell.toggle_panel("left"), self),
                ("Ctrl+Alt+B", lambda: self.shell.toggle_panel("right"), self),
                ("Ctrl+1", lambda: self.view.pick("graph"), self), ("Ctrl+2", lambda: self.view.pick("both"), self),
                ("Ctrl+3", lambda: self.view.pick("code"), self),
                ("Ctrl+D", lambda: self.tree_key("copy"), tree), ("F2", lambda: self.tree_key("rename"), tree),
                ("Delete", lambda: self.tree_key("trash"), tree), ("Shift+F10", self.sidebar.keyboard_menu, tree),
                ("Ctrl+D", lambda: self.node_key("duplicate"), canvas), ("F2", lambda: self.node_key("rename"), canvas)):
            shortcut = QShortcut(QKeySequence(key), scope)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(callback)
        # Esc leaves a page that is only read, such as the guide, for what was open before it.
        self.leave = QShortcut(QKeySequence("Esc"), self.source)
        self.leave.setContext(Qt.WidgetWithChildrenShortcut)
        self.leave.activated.connect(self.previous)
        self.leave.setEnabled(False)
        QApplication.instance().focusChanged.connect(self.focus_moved)
        self.refresh()
        if new or not (name or self.active):
            self.create_processor()
        else:
            self.open_processor(name or self.active)

    # What is on screen -----------------------------------------------------------------------------

    def creating(self):
        return self.book.currentWidget() is self.creator

    def reviewing(self):
        return self.book.currentWidget() is self.chat.reader

    def editing(self):
        return self.book.currentWidget() is self.desk and bool(self.doc)

    def show_book(self):
        """Back to the editor, or to the sheet that was open before a review."""
        self.book.setCurrentWidget(self.desk if self.doc else self.blank)
        if self.doc:
            self.layout_mode(self.mode)

    def small(self):
        return self.shell.width() < 1200 or self.shell.height() < 860

    def panel_shown(self, side):
        if side == "left":
            return not self.left.isHidden()
        return not self.visual.properties.isHidden() if self.drawing_open() else None

    def show_panel(self, side, shown):
        """Open or close a side panel. The choice is kept for the next time."""
        if self.panel_shown(side) in (None, shown):
            return
        if side == "left":
            if not shown and self.side.width() > 100:
                self.layouts[self.tab_key] = self.side.sizes(), self.vertical.sizes()
            self.left.setVisible(shown)
            if shown:
                self.arrange_columns()
        else:
            self.visual.properties.setVisible(shown)
        try:
            mark(self.home.root / f"studio-hide-{side}", not shown)
        except (OSError, ValueError) as error:
            self.shell.warn(str(error))
        self.panels_changed()
        QTimer.singleShot(0, self, self.fit_header)

    def panels_changed(self):
        if self.shell.current is self:
            self.shell.show_panels()

    def left_tab(self, key):
        """A key that names a tab of the left panel also opens the panel."""
        self.show_panel("left", True)
        self.sidebar.tab(key)

    def tab_changed(self, key):
        """Each left tab keeps its own split positions. Chat starts with half of the window."""
        previous = getattr(self, "tab_key", None)
        if previous and self.side.width() > 100 and not self.left.isHidden():
            self.layouts[previous] = self.side.sizes(), self.vertical.sizes()
        self.tab_key = key
        if key != "chat" and self.reviewing():
            self.chat.back()
        self.left.setMinimumWidth(CHAT_LEAST if key == "chat" else NARROW)
        self.arrange_columns()
        if key == "chat":
            self.show_panel("left", True)
            self.chat.set_target()
            self.chat.input.setFocus()
        self.show_keys()

    def arrange_columns(self, reset=False):
        total = sum(self.side.sizes()) or self.side.width()
        if total < 200 or self.left.isHidden():
            return
        key = getattr(self, "tab_key", "files")
        if reset:
            self.layouts.pop(key, None)
        saved = self.layouts.get(key)
        if saved and abs(sum(saved[0]) - total) < 4:
            self.side.setSizes(saved[0])
            if sum(saved[1]) and not reset:
                self.vertical.setSizes(saved[1])
            return
        # Chat takes half at any size. Never three panes side by side.
        left = max(CHAT_LEAST, round(total * CHAT)) if key == "chat" else NARROW if self.small() else WIDTH
        self.side.setSizes([left, total - left])

    def drawer(self, panel, shown):
        """Open or close the result drawer. Its height comes from the code pane alone.

        The graph keeps its size, so no node moves away from the pointer that started the test. With
        the code hidden the drawer covers the lower part of the canvas, which stays as it was drawn.
        """
        rows = self.vertical.sizes()
        self.canvas.still = True
        try:
            self.home_drawer()
            panel.setVisible(shown)
            self.page.layout().activate()
            # Lay the stack out now, while the canvas is held still, and not at the next turn of the event loop.
            self.bench.layout().activate()
            self.bench.updateGeometry()
            self.pile.invalidate()
            self.pile.activate()
            if self.page.isVisible() and self.source.isVisible() and sum(rows) > 100:
                total = sum(self.vertical.sizes())
                top = min(rows[0], max(total - self.source.minimumHeight(), 96))
                self.vertical.setSizes([top, total - top])
        finally:
            self.canvas.still = False

    def home_drawer(self):
        """In Graph view the result opens between the canvas and the inspector, which therefore stays
        where it is, with the button that started the test. Otherwise it opens above the test bar."""
        panel = self.bench.drawer
        above = self.page.layout()
        graph = not self.page.isHidden() and self.source.isHidden()
        if graph and above.indexOf(panel) < 0:
            above.insertWidget(1, panel)
        elif not graph and self.bench.content.indexOf(panel) < 0:
            self.bench.content.insertWidget(0, panel)

    def arrange_rows(self, reset=False):
        total = sum(self.vertical.sizes())
        if total > 100 and (reset or not getattr(self, "rows_set", False)):
            self.rows_set = True
            self.vertical.setSizes([total * SHARE[0] // 100, total * SHARE[1] // 100])

    def resizeEvent(self, event):
        super().resizeEvent(event)
        QTimer.singleShot(0, self, self.arrange_panes)

    def arrange_panes(self):
        small = self.small()
        self.bench.narrow(small)
        if self.sidebar.tree.brief != small:
            self.sidebar.tree.brief = small
            self.sidebar.tree.viewport().update()
        self.fit_header()
        self.show_keys()

    def focus_moved(self, *_):
        try:
            if not self.departed and self.shell.current is self:
                self.show_keys()
        except RuntimeError:  # The window closed while the focus was on its way out.
            pass

    def part(self):
        """The sheet that is open, else the part of the page that has the focus."""
        if self.creating():
            return "new"
        if self.reviewing():
            return "request" if self.chat.reader.outgoing else "review"
        focus = QApplication.focusWidget()
        for part, name in ((self.chat, "chat"), (self.bench, "test"), (self.source, "editor"),
                           (self.canvas, "canvas"), (self.sidebar.tree, "tree")):
            if focus is not None and (focus is part or part.isAncestorOf(focus)):
                return name
        return "other"

    def keys(self):
        """The keys that do something right now, for what has the focus. A key that is refused is not named."""
        part, d = self.part(), self.doc
        if self.drawing_open() and part not in ("chat", "tree"):
            return DRAWN_KEYS
        editing = self.editing()
        runs = editing and self.bench.isVisible() and self.bench.go.isEnabled()
        save = ("Ctrl+S  Save",) if editing and self.unsaved and not d.readonly else ()
        test = ("Ctrl+Enter  Run test",) if runs else ()
        if part == "editor" and editing:
            if d.readonly or self.source.doc and self.source.doc.readonly:
                back = next((self.docs[p] for p in reversed(self.trail) if p in self.docs), None)
                return (*((f"Esc  Back to {self.label_of(back)}",) if back else ()), "Ctrl+K  Find file",
                        "Alt+1 2 3  Files, Docs, Chat")
            return (*(save or ("Ctrl+S  Save",)), *test, "F12  Definition",
                    *(("Ctrl+1 2 3  View",) if d.graph else ()))
        if part == "canvas" and editing and d.graph:
            key = self.canvas.selected_key()
            node = None if key is None or isinstance(key, tuple) else self.canvas.diagram.names.get(key)
            change = self.canvas.editable
            if isinstance(key, tuple):
                return (*(("Del  Disconnect",) if change else ()), "F  Zoom to fit", *test)
            if node is None:
                return (*(("Right-click  Add a node",) if change else ()), "F  Zoom to fit", *test, *save)
            function = node.kind == "node"
            return (*(("Enter  Open code",) if function else ()),
                    *(("Del  Remove from graph",) if change and node.kind != "source" else ()),
                    *(("Ctrl+D  Duplicate",) if change and function else ()),
                    "F  Zoom to fit", *test)
        if part == "tree":
            tree = self.sidebar.tree
            item = tree.marked or tree.currentItem()
            path = getattr(item, "path", None)
            if path is None:
                return ("Ctrl+K  Find file", "Ctrl+Shift+N  New")
            if is_graph(path):  # The graph keeps its name and its place: it is what makes the folder run.
                return ("Enter  Open", "Ctrl+K  Find file")
            return ("Enter  Open", "F2  Rename", "Ctrl+D  Duplicate", "Del  Move to Trash", "Ctrl+K  Find file")
        if part in KEYS and part != "other":
            return KEYS[part]
        return (*KEYS["other"][:2], *save, KEYS["other"][2])

    def show_keys(self):
        keys = self.keys()
        self.hint = GAP.join(keys[:4] if self.small() else keys)
        if self.shell.current is self and not self.shell.expire.isActive():
            self.shell._hint()

    def shown(self):
        super().shown()
        QTimer.singleShot(0, self, self.first_layout)

    def first_layout(self):
        self.arrange_panes()
        self.arrange_columns()
        self.arrange_rows()

    def event(self, event):
        # Another program may have written a post-processor while this window was in the back.
        if event.type() == QEvent.WindowActivate and not self.departed and hasattr(self, "settle"):
            self.settle.start()
        return super().event(event)

    # The library -------------------------------------------------------------------------------

    def refresh(self):
        self.draft_key = None
        self.lives, self.recipes = {}, {}
        self.items = library.entries(self.root)
        self.active_path = self.root / self.active if self.active else None
        self.sidebar.fill(self.items, self.active_path, self.doc.path if self.doc else None)
        wanted = {str(self.root), *(str(e.path) for e in self.items if e.folder)}
        watched = set(self.watch.directories())
        if stale := watched - wanted:
            self.watch.removePaths(sorted(stale))
        if fresh := wanted - watched:
            self.watch.addPaths(sorted(fresh))

    def disk_changed(self):
        """Show what changed on disk. A draft is never replaced, and nothing moves while a file saves."""
        if self.departed or self.busy:
            return
        self.active = self.home.preset()
        self.refresh()
        shown = [d for d in {id(d): d for d in (self.doc, self.source.doc) if d}.values()]
        stale = [d for d in shown if d.path.is_relative_to(self.root) and not d.pending and not d.dirty
                 and not d.readonly and (not d.path.exists() or d.outdated)]
        if stale and not self.creating() and not self.reviewing():
            self.safe(self.reload_unchanged)
        else:
            self.status()

    def active_changed(self):
        if not self.departed:
            self.active = self.home.preset()
            self.refresh()
            self.status()

    def find(self):
        if self.reviewing():
            self.chat.reader.files.setFocus()
        else:
            self.show_panel("left", True)
            self.sidebar.find()

    def folder_of(self, path):
        """The top-level folder that holds a path, or None for a loose file and anything outside."""
        if not path.is_relative_to(self.root) or path.parent == self.root or path == self.root:
            return path if path.parent == self.root and path != self.root and self.is_folder(path) else None
        return self.root / path.relative_to(self.root).parts[0]

    def is_folder(self, path):
        return path.is_dir() or any(p != path and p.is_relative_to(path) for p in self.docs)

    def entry_of(self, folder):
        """The graph of a folder, saved or still a draft."""
        entry = folder / post_files.ENTRY
        return entry if entry.is_file() or entry in self.docs else None

    def processors(self):
        return sorted({e.path.parent for e in self.items if is_graph(e.path) and e.path.parent.parent == self.root})

    def selectable(self, path):
        """The name under which dictation can use a folder or loose file, or '' when it cannot."""
        if path is None or path.parent != self.root:
            return ""
        try:
            if path.is_dir():
                usable = (path / post_files.ENTRY).is_file() or any(
                    p.is_file() and os.access(p, os.X_OK) for p in path.iterdir() if not p.name.startswith("."))
            else:
                usable = path.is_file() and os.access(path, os.X_OK)
        except OSError:
            usable = False
        return path.name if usable else ""

    def use_name(self):
        d = self.doc
        if not d or d.readonly or d.pending or not d.path.is_relative_to(self.root):
            return ""
        return d.owner or self.selectable(self.folder_of(d.path) or d.path)

    # Opening -----------------------------------------------------------------------------------

    def load(self, name):
        """A change to the recording steps may have replaced the single entry."""
        self.docs = {path: doc for path, doc in self.docs.items() if doc.dirty or doc.pending}
        self.doc = None
        self.trail.clear()
        self.refresh()
        self.open_processor(name)

    def open_processor(self, name):
        """Open what dictation knows by this name: a folder with a graph, a folder of scripts, or a file."""
        target = self.root / name if name else None
        try:
            if target is None or not os.path.lexists(target):
                raise ValueError("Choose a post-processor on the left, or create one.")
            self.open_path(checked(self.root, target))
            if self.drawing_open():
                return
            if self.doc is None or self.folder_of(self.doc.path) not in (target, None) and self.doc.path != target:
                raise ValueError("This folder has no Python or prompt file to edit here.")
        except (OSError, ValueError, RecursionError) as error:
            self.show_blank(name or "No post-processor is open", str(error), steps=bool(name))

    def show_blank(self, title="No post-processor is open", detail="", *, steps=False):
        """Nothing is open: say so in the middle of the pane, with the two ways on from here."""
        if self.doc is not None:
            self.shell.warn(f"{title} · {detail}")
            return
        usable = bool(self.active) and os.path.lexists(self.root / self.active) and title != self.active
        self.blank_name.setText(title)
        self.blank_info.setText(detail or ("Choose one on the left, or start a new one." if self.items
                                           else "Create your first post-processor, or describe it in Chat."))
        self.reopen.setText(f"Open {self.active}")
        self.reopen.setVisible(usable)
        self.fresh.setObjectName("" if usable else "primary")
        self.fresh.style().unpolish(self.fresh)
        self.fresh.style().polish(self.fresh)
        self.steps.setVisible(steps)
        self.fresh.show()
        self.furnish.hide()
        self.bin.hide()
        self.noted = None
        self.book.setCurrentWidget(self.blank)
        self.sidebar.node.setEnabled(False)
        self.sidebar.create.setEnabled(True)
        self.sidebar.reveal(None)  # Nothing is open, so no row may look as if it were.
        self.sidebar.show_open(None)
        self.initial = self.reopen if usable else self.fresh
        self.show_keys()

    def show_empty(self, folder):
        """A folder with nothing to edit explains itself in the pane, with what can be done about it."""
        try:
            bare = not any(not p.name.startswith(".") for p in folder.iterdir())
        except OSError:
            bare = True
        self.noted = folder
        self.blank_name.setText(folder.name)
        self.blank_info.setText(
            ("This folder is empty. It is not a post-processor yet: there is nothing in it to run or to edit."
             if bare else "Nothing in this folder can be edited here. Studio opens Python files and prompts.")
            + "\nAdd a first function to it, or move it to Trash.")
        saved = folder in self.sidebar.tree.items and self.sidebar.tree.items[folder].entry is not None
        self.reopen.hide()
        self.fresh.hide()
        self.steps.hide()
        self.furnish.show()
        self.bin.setVisible(saved)
        self.book.setCurrentWidget(self.blank)
        self.sidebar.node.setEnabled(False)
        self.sidebar.reveal(folder)
        self.sidebar.show_open(folder)
        self.initial = self.furnish
        self.show_keys()

    def visit(self, doc, *, remember=True):
        if doc.path in self.docs:
            known = self.docs[doc.path]
            if doc.owner:
                known.owner = doc.owner
            doc = known
        if self.doc is not doc and self.doc and remember:
            self.trail = [*self.trail[-60:], self.doc.path]
        if doc.path not in self.docs and doc.graph:
            self.read_positions(doc)
        self.book.setCurrentWidget(self.desk)
        self.sidebar.show_nodes(False)
        self.docs[doc.path] = doc
        self.doc = doc
        self.render()

    def previous(self):
        def go():
            while self.trail:
                if doc := self.docs.get(self.trail.pop()):
                    self.visit(doc, remember=False)
                    return
            self.status()
        self.flush(go)

    def display_name(self, doc):
        if doc.path.is_relative_to(self.root):
            return str(doc.path.relative_to(self.root))
        return doc.path.name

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

    def tab_paths(self, doc):
        """One tab per file of what is open: the graph, its nodes, their prompts, then the rest of the folder."""
        paths = [doc.path]
        if doc.readonly and not doc.path.is_relative_to(studio.EXAMPLES):
            return paths
        todo = list(studio.linked_paths(doc))
        while todo and len(paths) < 40:
            path = todo.pop(0)
            if path in paths:
                continue
            try:
                child = self.buffer(path)
            except (OSError, ValueError):
                continue
            paths.append(path)
            if child.python and not child.graph:
                todo[:0] = [p for p in studio.linked_paths(child) if p.suffix in (".md", ".txt")]
        folder = doc.path.parent
        if doc.path.is_relative_to(self.root) and folder != self.root:
            beside = {e.path for e in self.items if e.path.parent == folder and e.path.suffix in EDITABLE
                      and e.kind not in ("Folder", "Link", "Protected")}
            beside |= {p for p, d in self.docs.items() if p.parent == folder and d.pending}
            paths += sorted(beside - set(paths), key=lambda p: rank(p, False))
        # The same order as in the tree: the graph, its functions, its prompts. Files from elsewhere come last.
        here = [p for p in paths[1:] if p.parent == folder]
        return [paths[0], *sorted(here, key=lambda p: rank(p, False)), *(p for p in paths[1:] if p.parent != folder)]

    def selected_file(self):
        """The file of the selected function node, or None."""
        d = self.doc
        if not d or not d.graph or self.drawing_error:
            return None
        node = self.canvas.diagram.names.get(self.canvas.selected_key())
        try:
            return self.node_path(node) if node and node.path else None
        except (OSError, ValueError):
            return None

    def prompts_of(self, path):
        try:
            return [p for p in studio.linked_paths(self.buffer(path)) if p.suffix in (".md", ".txt")]
        except (OSError, ValueError):
            return []

    def display_selection(self, preferred=None, *, follow_binding=True):
        """Point the editor at the selected node's file, or at the graph for anything else."""
        d = self.doc
        primary = d
        if d.graph and not self.drawing_error:
            if path := self.selected_file():
                try:
                    primary = self.buffer(path)
                except (ValueError, OSError) as error:
                    self.shell.warn(f"Cannot open {path.name} · {error}")
        paths = self.tab_paths(d)
        current = primary
        if preferred is not None and preferred != primary.path:
            try:
                current = d if preferred == d.path else self.buffer(preferred)
            except (ValueError, OSError) as exc:
                self.shell.warn(str(exc))
        if current.path not in paths:
            paths.append(current.path)
        self.source_paths = paths
        if self.source.doc is not current or self.source.code.text() != current.source:
            self.source.show_doc(current)
        self.source.files(paths, current.path)
        if follow_binding and current is d and d.graph and not self.drawing_error and d.focus:
            self.source.show_binding(d.focus[0] if isinstance(d.focus, tuple) else d.focus)
        if self.sidebar.path() != current.path:
            self.sidebar.reveal(current.path)
        self.status()

    def show_file(self, path):
        """Show one file of the open graph: its node is selected, and nothing on the canvas moves."""
        d = self.doc
        if d.graph and not self.drawing_error:
            for node in self.canvas.diagram.boxes:
                if node.path and Path(os.path.abspath(d.path.parent / node.path)) == path:
                    if self.canvas.selected_key() != node.name:
                        self.canvas.scene().clearSelection()
                        self.canvas.blocks[node.name].setSelected(True)
                    self.follow.stop()
                    break
        if self.mode == "graph":
            self.layout_mode("both")
        self.display_selection(path)

    # The header --------------------------------------------------------------------------------

    def group(self, doc):
        """Everything Save writes: the open file, what it links to, and the other tabs with edits."""
        found = list(studio.related(self.root, doc, self.docs))
        for path in self.source_paths:
            other = self.docs.get(path)
            if other and other not in found and (other.dirty or other.pending) and not other.readonly:
                found.append(other)
        return found

    def in_use(self):
        return self.doc is not None and bool(self.use_name()) and self.use_name() == self.active

    def use_title(self):
        # The button that changes what dictation runs always says so in full.
        return GLYPHS["dot"] + "  In use" if self.in_use() else "Use for dictation"

    def fit_header(self):
        """A short header gives up room in a fixed order: the remark, the word "unsaved", the room around
        the view names, the slots of controls that are not shown, and only then letters of the name.
        "Use for dictation" is never shortened."""
        d = self.doc
        wide = self.top.width()
        full = wide >= 700
        fixed = not d or not d.readonly
        self.view.setFixedWidth(204 if full else 168)
        self.save_button.setFixedWidth(84 if full else 62)
        # Beside a half-width chat in the small window only "In use", which is short, gets a short slot.
        self.use_button.setFixedWidth(96 if wide < 560 and self.in_use() else USE)
        self.use_button.setText(self.use_title())
        self.icon.setVisible(wide >= 520)
        self.show_tag()
        if d is not None:  # Under 560 px a file with nothing to save gives that slot to the name.
            self.save_button.setVisible(not d.readonly and (wide >= 560 or bool(self.unsaved)))
        slots = (self.view, self.save_button, self.use_button)
        room = wide - 4 - sum(w.sizeHint().width() + 10 for w in (self.icon, self.tag) if not w.isHidden())
        shown = sum(w.width() + 10 for w in slots if not w.isHidden())
        kept = sum(w.width() + 10 for w in slots if w.isHidden()) if fixed and wide >= 560 else 0
        name = self.heading.sizeHint().width()
        link = self.offer.sizeHint().width() + 10 if self.offer.text() else 0
        # An empty slot is kept so that Save and Use stay where they are, unless the name needs it, or the
        # words that say what a folder without a graph is.
        words = self.remark.fontMetrics().horizontalAdvance(self.remark.text()) + 24 if self.remark.text() and (not d or not d.graph) else 0
        keep = kept > 0 and room - shown - kept >= name + link + words
        for widget in slots:
            policy = widget.sizePolicy()
            if policy.retainSizeWhenHidden() != keep:
                policy.setRetainSizeWhenHidden(keep)
                widget.setSizePolicy(policy)
        room -= shown + (kept if keep else 0)
        self.heading.least = max(40, min(name, room))
        self.heading.updateGeometry()
        offer = bool(link) and room - name >= link
        self.offer.setVisible(offer)
        spare = room - name - (link if offer else 0) - 10
        self.remark.setMaximumWidth(max(90, spare))
        self.remark.setVisible(bool(self.remark.text()) and spare >= 90)

    def live(self, folder):
        """The Luna step saved in front of this folder's graph, read once per look at the library."""
        if folder not in self.lives:
            try:
                before = chain.before_graph(folder, self.entry_of(folder))
            except (OSError, ValueError, KeyError, TypeError):
                before = ()
            self.lives[folder] = before[0] if before else None
        return self.lives[folder]

    def recipe(self, folder):
        """What this Python post-processor is as nodes, or None. Read once per look at the library."""
        if folder not in self.recipes:
            self.recipes[folder] = redraw.recipe(folder)
        return self.recipes[folder]

    def show_tag(self):
        d, count = self.doc, len(self.unsaved)
        wide = self.top.width() >= 820
        text = "Read-only" if d and d.readonly else "" if not count else \
            f"{GLYPHS['dot']}  {count} unsaved" if wide else f"{GLYPHS['dot']} {count}"
        self.tag.setText(text)
        self.tag.setToolTip(f"{count} unsaved file{'s' if count != 1 else ''}" if count else "")
        self.tag.setStyleSheet(f"background:transparent; color:{MUTED if d and d.readonly else GOLD}")
        self.tag.setVisible(bool(text))

    def offered(self):
        d = self.doc
        if d is None:
            return
        if d.readonly:
            self.previous()
        elif self.offers_nodes:
            self.draw_as_nodes(self.folder_of(d.path))
        else:
            self.clone(d.path)

    def status(self):
        d = self.doc
        self.drawing_status()
        if not d or self.opening:
            return
        name = self.use_name()
        active = bool(name) and name == self.active
        changed = [other for other in self.docs.values() if other.dirty or other.pending]
        inside = d.path.is_relative_to(self.root)
        folder = self.folder_of(d.path) if inside else None
        guide = d.path == author.GUIDE
        self.full_title = folder.name if folder else "Authoring guide" if guide else d.path.name
        self.heading.setText(self.full_title)
        self.heading.setToolTip(str(d.path))
        whole = bool(folder and self.entry_of(folder))
        self.icon.setText(GLYPHS["lock" if d.readonly else "graph" if whole else "folder" if folder else "file"])
        self.icon.setStyleSheet(f"background:transparent; color:{MUTED if d.readonly else VIOLET if whole else GOLD}")
        # A script folder has no graph to draw, and a loose file is not in a folder yet. Say which, once.
        live = self.live(folder) if whole else None
        scripts = []
        if folder and not whole:
            try:
                scripts = sorted(p.name for p in folder.iterdir()
                                 if p.is_file() and not p.name.startswith(".") and os.access(p, os.X_OK))
            except OSError:
                pass
        kind = (f"runs {scripts[0]}, no graph" if len(scripts) == 1 else
                f"runs {len(scripts)} scripts in order, no graph" if scripts else
                "files only, nothing here runs for dictation")
        self.remark.setText(("Luna live preview" if live.mode == "preview" else "Luna live editing") if live else
                            "" if d.readonly or whole or not inside else
                            kind if folder else "loose file, not in a folder yet")
        self.remark.setToolTip(f"Luna runs before this graph on every dictation. {live.disclosure()}"
                               if live else "")
        back = next((self.docs[p] for p in reversed(self.trail) if p in self.docs), None) if d.readonly else None
        loose = inside and not folder and not d.pending and d.python and self.callable
        self.offers_nodes = bool(whole and not d.readonly and not live and self.recipe(folder))
        self.offer.setText(f"{GLYPHS['back']}  Back to {self.label_of(back)}" if back else
                           "Open as nodes" if self.offers_nodes else "Make a post-processor…" if loose else "")
        self.offer.setToolTip("Show every step as a node that is set in a sidebar. The request stays the same, and the Python "
                              "files are kept" if self.offers_nodes else "")
        # Links to the first modified file are stable while typing inside it.
        # Recompute on a change of entry, reload, or change of the modified set.
        key = (id(d), tuple(self.source_paths), *(id(item) for item in changed))
        if self.draft_key != key:
            self.unsaved = [item for item in self.group(d) if item.dirty or item.pending]
            self.draft_key = key
        count = len(self.unsaved)
        self.related_draft = bool(count)
        self.save_button.setText("Save" if count else "Saved")
        self.save_button.setObjectName("primary" if count else "saved")
        self.save_button.style().unpolish(self.save_button)
        self.save_button.style().polish(self.save_button)
        self.save_button.setEnabled(bool(count) and not self.busy)
        self.save_button.setVisible(not d.readonly)
        self.save_button.setToolTip("Save every changed file of this post-processor   Ctrl+S")
        # Mint is for Save, Run test, Send and Use as draft. Choosing what dictation runs is a plain button.
        self.use_button.setVisible(bool(name))
        self.use_button.setObjectName("inuse" if active else "")
        self.use_button.style().unpolish(self.use_button)
        self.use_button.style().polish(self.use_button)
        self.use_button.setEnabled(not active and not count and not self.busy)
        self.use_button.setToolTip("Dictation uses this post-processor now" if active else
                                   "Save first. Dictation uses the saved files." if count else
                                   f"Use {name} for your next dictation")
        self.view.setVisible(d.graph)
        self.leave.setEnabled(d.readonly and any(p in self.docs for p in self.trail))
        self.view.show_choice(self.mode if d.graph else "code")
        python = d.python and (d.graph or self.callable) and (not d.readonly or
                                                              d.path.is_relative_to(studio.EXAMPLES))
        self.bench.setVisible(python)
        self.bench.go.setEnabled(python and not self.drawing_error and not self.busy)
        self.bench.whole(d.graph)
        making = self.creating()
        self.sidebar.create.setEnabled(not making)
        self.sidebar.node.setEnabled(d.graph and not d.readonly and not self.drawing_error and not making)
        self.sidebar.node.setToolTip(f"Add a node to {self.full_title}" if self.sidebar.node.isEnabled()
                                     else "Open a post-processor with a graph to add a node")
        if self.sidebar.current() == "chat":
            self.chat.set_target()
        self.sidebar.show_open(folder)
        self.reference.read(guide)
        self.fit_header()
        self.show_keys()

    def label_of(self, doc):
        folder = self.folder_of(doc.path) if doc.path.is_relative_to(self.root) else None
        return folder.name if folder else doc.path.name

    def layout_mode(self, mode):
        d = self.doc
        if mode == "graph" and self.drawing_error:
            self.shell.warn(self.drawing_error)
            mode = "both"
        self.mode = mode
        shown = mode if d and d.graph else "code"
        self.page.setVisible(shown != "code")
        self.source.setVisible(shown != "graph")
        self.canvas.still = True
        try:
            self.home_drawer()
        finally:
            self.canvas.still = False
        self.initial = self.source.code if self.page.isHidden() else self.canvas
        self.status()
        QTimer.singleShot(0, self, self.arrange_rows)

    def render(self):
        d = self.doc
        self.follow.stop()
        self.redraw.stop()
        self.opening = True
        self.drawing_error = ""
        self.stage.pause("")
        self.callable = d.python and studio.callable_source(d.source)
        try:
            self.bench.reset()
            self.canvas.editable = d.graph and not d.readonly
            if d.graph:
                self.sync_diagram(force=True)
            else:
                self.inputs.select(None, None, True)
        finally:
            self.opening = False
        self.display_selection()
        self.layout_mode(self.mode)
        (self.initial if self.source.reader.isHidden() else self.source.reader).setFocus()

    def sync_editor(self, text):
        doc = self.source.doc
        if doc is None or doc.readonly or doc.source == text:
            return
        was = doc.dirty
        doc.edit(text, focus=doc.focus)
        self.bench.reset()
        if doc is self.doc:
            if doc.graph:
                self.redraw.start()
            else:
                self.callable = doc.python and studio.callable_source(text)
        elif doc.python:
            self.redeclare()
        self.source.files(self.source_paths, doc.path)
        if was != doc.dirty:
            self.sidebar.fill(self.items, self.active_path, self.doc.path)
            self.sidebar.reveal(doc.path)
        self.status()

    def redeclare(self):
        """Draw the nodes again when the file of one now declares other inputs or outputs."""
        if self.canvas.diagram is None or self.drawing_error or not self.canvas.stale():
            return
        was_opening, self.opening = self.opening, True
        try:
            self.canvas.show_diagram(self.canvas.diagram, self.canvas.positions(), self.canvas.selected_key(), fit=False)
        finally:
            self.opening = was_opening

    def sync_diagram(self, *, force=False):
        self.redraw.stop()
        d = self.doc
        if not d.graph:
            return
        try:
            diagram = syntax.read(d.source).diagram
        except (ValueError, RecursionError) as error:
            self.drawing_error = ("A function alone won’t paste. Edit a node’s file, or keep the graph calls here."
                                  if studio.callable_source(d.source) else str(error))
            self.follow.stop()
            self.stage.pause(self.drawing_error)
            self.inputs.select(None, None, True)
            self.source.show()
            self.shell.warn("Graph paused · " + self.drawing_error)
        else:
            redraw = force or self.drawing_error or diagram != self.canvas.diagram
            self.drawing_error = ""
            self.stage.pause("")
            if redraw:
                if force and d.focus is None:
                    d.focus = next((n.name for n in diagram.boxes if n.path), None)
                was_opening, self.opening = self.opening, True
                try:
                    self.canvas.show_diagram(diagram, d.positions, d.focus)
                finally:
                    self.opening = was_opening
                self.inputs.select(diagram, self.canvas.selected_key(), d.readonly)
                if not was_opening:
                    self.display_selection(d.path, follow_binding=False)
        self.status()

    def flush(self, then):
        """Allow Neovim to report the last keystroke before changing editor contents."""
        if self.busy:
            return
        current = self.source.doc
        if current is None or current.readonly or not self.editing():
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

    # The canvas --------------------------------------------------------------------------------

    def selected(self, key):
        if not self.doc or not self.doc.graph:
            return
        diagram = self.canvas.diagram
        self.doc.focus = key
        self.inputs.select(diagram, key, self.doc.readonly)
        if isinstance(key, tuple):
            wire = diagram.names[key[0]].wires[key[1]]
            self.bench.inspect(wire.name, wire.port)
        else:
            self.bench.inspect(key)
        if not self.opening:
            self.follow.start()
        self.show_keys()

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

    def refresh_receipts(self, *_):
        reply = self.bench.reply
        self.canvas.receipts_for(reply["events"] if reply and self.bench.showing() else ())

    # Testing -----------------------------------------------------------------------------------

    def enter(self):
        if self.chat.input.hasFocus():
            self.chat.send()
        else:
            self.test_file()

    def test_file(self):
        if not self.editing() or self.bench.isHidden() or not self.bench.go.isEnabled():
            return

        def run():
            doc = self.doc
            if doc.graph and self.bench.scope.currentData() == "node":
                path = self.selected_file()
                if path is None:
                    raise ValueError("Select a function node, or test the whole graph.")
                doc = self.buffer(path)
            self.try_doc(doc)
        self.flush(run)

    def try_doc(self, doc):
        if doc.graph:
            syntax.read(doc.source).diagram.validate(runnable=True)
        root = studio.EXAMPLES if doc.path.is_relative_to(studio.EXAMPLES) else self.root
        linked = {d.path: d.source for d in studio.related(root, doc, self.docs, testing=True)[1:]}
        self.bench.run(root, doc.path, doc.source, linked)

    # Leaving -----------------------------------------------------------------------------------

    def can_leave(self):
        if self.reviewing():
            self.chat.back()
            return False
        if self.creating() and self.doc:
            self.cancel_create()
            return False
        if self.busy:
            self.shell.warn("Finishing a file operation.")
            return False
        dirty = [self.display_name(doc) for doc in self.docs.values() if doc.dirty or doc.pending and doc.source or
                 (doc is self.source.doc and not doc.readonly and self.source.code.text() != doc.source)]
        dirty += self.visual.unsaved() if self.visual is not None else []
        return not dirty or self.confirm("Discard unsaved edits?", "\n".join(dirty))

    def dispose(self):
        try:
            QApplication.instance().focusChanged.disconnect(self.focus_moved)
        except (RuntimeError, TypeError):
            pass
        self.follow.stop()
        self.redraw.stop()
        self.settle.stop()
        self.bench.stop()
        self.chat.stop()
        if self.visual is not None:
            self.visual.close_generators()
        self.source.code.dispose()
        super().dispose()
