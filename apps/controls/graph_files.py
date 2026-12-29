"""Local files and the callable library live in different, always reachable tabs."""
import json
from pathlib import Path

from PySide6.QtCore import QItemSelectionModel, QMimeData, QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QDrag, QIcon, QPainter, QPixmap
from PySide6.QtWidgets import (
    QAbstractItemView, QFrame, QLineEdit, QMenu, QStackedWidget, QTreeWidget, QTreeWidgetItem, QWidget,
)

from ...post import library
from ...post.studio import DEMOS
from .graph_canvas import MIME, VIOLET
from .theme import Button, GOLD, MINT, MUTED, SKY, box, font, line, pen

STYLE = """
QFrame#library {background:#19212d; border:1px solid #303e51; border-radius:12px;}
QTreeWidget {background:transparent; border:0; outline:none;}
QTreeWidget::item {padding:4px 0px; border-radius:5px;}
QTreeWidget::item:selected {background:#284342; color:#c4f9e5;}
QTreeWidget::item:hover {background:#263648;}
QFrame#library QPushButton {padding:5px 7px;}
"""
TINT = {"Folder": GOLD, "Python": SKY, "Post-processor": VIOLET, "Markdown": MINT,
        "Action": "#f1a990", "Example": MINT}


def icon(kind):
    pixmap = QPixmap(38, 38)
    pixmap.setDevicePixelRatio(2)
    pixmap.fill(Qt.transparent)
    p = QPainter(pixmap)
    p.setRenderHint(QPainter.Antialiasing)
    col = TINT.get(kind, MUTED)
    base = QColor(col)
    base.setAlpha(32)
    p.setBrush(base)
    p.setPen(pen(col, 1.2))
    if kind == "Folder":
        p.drawRoundedRect(QRectF(2, 5, 15, 11), 2, 2)
        p.drawLine(QPointF(3, 3), QPointF(8, 3))
        p.drawLine(3, 7, 16, 7)
    elif kind in ("Post-processor", "Example"):
        p.drawLine(5, 9, 13, 5)
        p.drawLine(5, 9, 13, 14)
        p.setBrush(QColor(col))
        for x, y in ((4, 9), (14, 4), (14, 14)):
            p.drawEllipse(QPointF(x, y), 2.1, 2.1)
    else:
        p.setPen(Qt.NoPen)
        p.drawRoundedRect(QRectF(1, 1, 17, 17), 4, 4)
        p.setPen(QColor(col))
        p.setFont(font(13, 600))
        p.drawText(QRectF(0, 0, 19, 19), Qt.AlignCenter,
                   {"Python": "ƒ", "Markdown": "M", "Action": "↗", "Link": "⌁"}.get(kind, "·"))
    p.end()
    return QIcon(pixmap)


SELECTION = "application/x-gruve-library-selection"


class Tree(QTreeWidget):
    moved = Signal(object, object)
    extending = False

    def __init__(self, title):
        super().__init__()
        self.setHeaderHidden(True)
        self.setAccessibleName(title)
        self.setIndentation(14)
        self.setIconSize(QSize(19, 19))
        self.setFont(font(14))
        self.setUniformRowHeights(True)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setTextElideMode(Qt.ElideMiddle)
        self.setMinimumWidth(80)
        self.setContextMenuPolicy(Qt.CustomContextMenu)

    def selection(self):
        return tuple(item.entry for item in self.selectedItems() if hasattr(item, "entry"))

    def mouseReleaseEvent(self, event):
        self.extending = bool(event.modifiers() & (Qt.ShiftModifier | Qt.ControlModifier))
        try:
            super().mouseReleaseEvent(event)
        finally:
            self.extending = False

    def startDrag(self, _):
        item = self.currentItem()
        selected = self.selection()
        if not item or not selected or any(not e.stamp or e.kind in ("Protected", "Link") for e in selected):
            return
        drag = QDrag(self)
        payload = QMimeData()
        if len(selected) == 1:
            payload.setData(MIME, str(selected[0].path).encode())
        else:
            payload.setData(SELECTION, json.dumps([str(e.path) for e in selected]).encode())
        drag.setMimeData(payload)
        drag.setPixmap(self.viewport().grab(self.visualItemRect(item)))
        drag.exec(Qt.CopyAction | Qt.MoveAction, Qt.CopyAction)

    def dragEnterEvent(self, event):
        if event.source() is self and any(event.mimeData().hasFormat(kind) for kind in (MIME, SELECTION)):
            event.acceptProposedAction()

    dragMoveEvent = dragEnterEvent

    def dropEvent(self, event):
        if event.source() is not self:
            return
        target = self.itemAt(event.position().toPoint())
        if target and not getattr(target, "folder", None):
            target = target.parent()
        folder = getattr(target, "folder", self.root)
        if event.mimeData().hasFormat(SELECTION):
            paths = [Path(p) for p in json.loads(bytes(event.mimeData().data(SELECTION)))]
        elif event.mimeData().hasFormat(MIME):
            paths = [Path(bytes(event.mimeData().data(MIME)).decode())]
        else:
            return
        if folder and all(p in self.items for p in paths):
            self.moved.emit(tuple(self.items[p].entry for p in paths), folder)
        event.acceptProposedAction()


def add(parent, name, kind, tooltip=""):
    item = QTreeWidgetItem(parent, [name])
    item.setIcon(0, icon(kind))
    item.setToolTip(0, tooltip or kind)
    return item


class Sidebar(QFrame):
    action = Signal(str, object)

    def __init__(self, page, reference):
        super().__init__()
        self.page = page
        self.root = page.root
        self.setObjectName("library")
        self.setStyleSheet(STYLE)
        self.setMinimumWidth(196)
        self.setMaximumWidth(440)
        layout = box(self, vertical=True, gap=9, margin=10)
        self.files = Button("Files", lambda: self.tab(0))
        self.api = Button("Reference", lambda: self.tab(1))
        for btn in (self.files, self.api):
            btn.setCheckable(True)
        self.new = Button("+ File", self.new_menu, name="Create a file or folder")
        self.new.setToolTip("New function, prompt or folder")
        layout.addLayout(line((self.files, 1), (self.api, 2), gap=5))
        self.stack = QStackedWidget()
        layout.addWidget(self.stack, 1)
        folder = QWidget()
        self.stack.addWidget(folder)
        self.stack.addWidget(reference)
        column = box(folder, vertical=True, gap=8)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find files…")
        self.search.setAccessibleName("Find post-processor files")
        self.search.setClearButtonEnabled(True)
        self.search.textChanged.connect(self.filter)
        self.refresh = Button("↻", lambda: self.action.emit("refresh", None), "link", name="Refresh files")
        self.refresh.setToolTip("Refresh files from disk")
        column.addLayout(line((self.search, 1), self.refresh, gap=2))
        self.tree = Tree("Post-processor files")
        self.tree.root = self.root
        self.tree.setSelectionMode(QAbstractItemView.ExtendedSelection)
        self.tree.setToolTip("Shift selects a range. Ctrl selects individual files. Drag the selection into a folder.")
        self.tree.setDragDropMode(QAbstractItemView.DragDrop)
        self.tree.setDefaultDropAction(Qt.CopyAction)
        self.tree.setDragEnabled(True)
        self.tree.setAcceptDrops(True)
        self.tree.itemClicked.connect(lambda item, _: self.activated(item, browse=True))
        self.tree.itemActivated.connect(self.activated)
        self.tree.customContextMenuRequested.connect(self.context_menu)
        self.tree.moved.connect(lambda old, new: self.action.emit("move", (old, new)))
        self.tree.items = {}
        column.addWidget(self.tree, 1)
        self.create = Button("+ New post-processor", lambda: self.action.emit("new", "graph"), "primary",
                             name="New post-processor")
        self.create.setToolTip("Create a runnable Python file and its graph   Ctrl+Shift+N")
        self.examples = Button("Examples", self.examples_menu, "link")
        column.addLayout(line(self.new, None, self.examples))
        column.addWidget(self.create)
        self.tab(0)

    def tab(self, index):
        self.stack.setCurrentIndex(index)
        self.files.setChecked(index == 0)
        self.api.setChecked(index == 1)

    def find(self):
        self.tab(0)
        self.search.setFocus()
        self.search.selectAll()

    def fill(self, entries, active):
        tree = self.tree
        prev = self.path()
        opened = {path for path, item in tree.items.items() if item.isExpanded()}
        tree.clear()
        tree.items = {}
        root = add(tree, "presets", "Folder", str(self.root))
        root.folder = self.root
        root.setFont(0, font(14, 600))
        root.setForeground(0, QColor(GOLD))
        tree.items[self.root] = root
        existing = {e.path for e in entries}
        pending = {p for p, d in self.page.docs.items() if d.pending and d.dirty and p not in existing
                   and (p.parent == self.root or p.parent in existing)}
        drafts = [library.Entry(p, "Python" if p.suffix == ".py" else "Markdown", ()) for p in pending]
        for entry in sorted([*entries, *drafts], key=lambda e: (len(e.path.parts), not e.folder, e.path.name.casefold())):
            path = entry.path
            title = path.name
            if path in pending:
                title += "   draft"
            elif path == active and not entry.folder:
                title += "   •"
            item = add(tree.items[path.parent], title, entry.kind, f"{entry.kind}  ·  {path.relative_to(self.root)}")
            item.entry = entry
            if title != path.name:
                item.setForeground(0, QColor(GOLD if path in pending else MINT))
            if entry.folder:
                item.folder = path
                item.setExpanded(path in opened or title != path.name)
            tree.items[path] = item
        if active in tree.items:
            for ancestor in active.parents:
                if ancestor in tree.items:
                    tree.items[ancestor].setExpanded(True)
        root.setExpanded(True)
        self.filter(self.search.text())
        self.reveal(prev)

    def path(self):
        item = self.tree.currentItem()
        return item.entry.path if getattr(item, "entry", None) else None

    def reveal(self, path):
        item = self.tree.items.get(path, self.tree.items.get(self.root))
        if item:
            self.tree.setCurrentItem(item, 0, QItemSelectionModel.ClearAndSelect)
            self.tree.scrollToItem(item)

    def filter(self, query):
        query = query.casefold().strip()
        visible = {self.root}
        for path in self.tree.items:
            if query in path.name.casefold():
                visible.update((path, *path.parents))
        for path, item in self.tree.items.items():
            item.setHidden(path not in visible)
            if query and path in visible:
                item.setExpanded(True)

    def activated(self, item, *_, browse=False):
        if len(self.tree.selectedItems()) > 1 or self.tree.extending:
            return
        if item and hasattr(item, "entry") and not item.entry.folder:
            self.action.emit("browse" if browse else "open", item.entry.path)

    def context_menu(self, point):
        tree = self.tree
        if point is not None:
            hit = tree.itemAt(point)
            if not hit or not hit.isSelected():
                tree.setCurrentItem(hit, 0, QItemSelectionModel.ClearAndSelect)
        item = tree.currentItem()
        entry = getattr(item, "entry", None)
        menu = QMenu(self)
        selected = tree.selection()
        if len(selected) > 1:
            action = menu.addAction(f"Move {len(selected)} items to…")
            action.setEnabled(all(e.stamp and e.kind not in ("Link", "Protected") for e in selected))
            action.triggered.connect(lambda: self.action.emit("choose-folder", selected))
            menu.setAttribute(Qt.WA_DeleteOnClose)
            menu.popup(tree.viewport().mapToGlobal(point if point is not None else tree.visualItemRect(item).bottomLeft()))
            return
        if entry and not entry.stamp:
            menu.addAction("Open draft").triggered.connect(lambda: self.action.emit("open", entry.path))
            menu.setAttribute(Qt.WA_DeleteOnClose)
            menu.popup(tree.viewport().mapToGlobal(point if point is not None else tree.visualItemRect(item).bottomLeft()))
            return
        if entry and not entry.folder:
            path = entry.path
            def command(title, key):
                menu.addAction(title).triggered.connect(lambda: self.action.emit(key, path))
            if entry.kind not in ("Link", "Protected"):
                command("Open file", "open")
                if self.page.is_node(entry):
                    graph = self.page.last_graph
                    if graph and not graph.readonly and graph.path != path and not self.page.creating():
                        command("Add to " + graph.path.name, "attach")
                    if entry.kind == "Python":
                        command("Make post-processor…", "make")
                command("Show uses", "uses")
                if entry.kind in ("Python", "Post-processor", "Markdown") or path.suffix == ".txt":
                    command("Duplicate…", "copy")
                menu.addSeparator()
        else:
            self.populate(menu, folder=entry.path if entry else self.root)
            if entry:
                menu.addSeparator()
        if entry and entry.kind not in ("Protected", "Link"):
            menu.addAction("Rename…").triggered.connect(lambda: self.action.emit("rename", entry.path))
            menu.addAction("Move to…").triggered.connect(lambda: self.action.emit("choose-folder", entry.path))
            menu.addAction("Move to Trash…").triggered.connect(lambda: self.action.emit("trash", entry))
        if menu.isEmpty():
            menu.deleteLater()
            return
        menu.setAttribute(Qt.WA_DeleteOnClose)
        menu.popup(tree.viewport().mapToGlobal(point if point is not None else tree.visualItemRect(item).bottomLeft()))

    def populate(self, menu, *, folder=None):
        if folder:
            menu.addAction("New post-processor…").triggered.connect(
                lambda: self.action.emit("new-here", folder))
        for title, key in (("New Python function…", "function"),
                           ("Generate text…", "model"), ("Score a decision…", "score"),
                           ("New prompt…", "prompt"), ("New folder…", "folder")):
            menu.addAction(title).triggered.connect(lambda _, option=key: self.action.emit("new", option))

    def new_menu(self):
        menu = QMenu(self)
        self.populate(menu)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        menu.popup(self.new.mapToGlobal(self.new.rect().bottomLeft()))

    def examples_menu(self):
        menu = QMenu(self)
        for key, (title, _) in DEMOS.items():
            menu.addAction(title).triggered.connect(lambda _, ex=key: self.action.emit("example", ex))
        menu.setAttribute(Qt.WA_DeleteOnClose)
        menu.popup(self.examples.mapToGlobal(self.examples.rect().bottomLeft()))
