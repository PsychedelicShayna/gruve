"""The left column: Files, Docs and Chat behind one switch, and the library tree.

The library is flat. Every top-level folder is one post-processor, and the file `main.graph.py`
in it is the graph. Older top-level files stay in a "Loose files" group until they are tidied up.
"""
import json
from pathlib import Path

from PySide6.QtCore import QItemSelectionModel, QMimeData, QSize, Qt, Signal
from PySide6.QtGui import QColor, QDrag
from PySide6.QtWidgets import (
    QAbstractItemView, QFrame, QHeaderView, QLineEdit, QSizePolicy, QStackedWidget, QTreeWidget, QTreeWidgetItem,
    QWidget,
)

from ...post.files import is_graph
from .graph_canvas import MIME
from .graph_code import file_icon
from .theme import GLYPHS, GOLD, MINT, MUTED, Button, Segmented, box, font, glyph_icon, label, rule

STYLE = """
QFrame#library {background:#19212d; border:1px solid #303e51; border-radius:10px;}
QTreeWidget {background:transparent; border:0; outline:none; padding:0; show-decoration-selected:1;}
QTreeWidget::item {padding:5px 0; border:0;}
QTreeWidget::item:selected {background:#213b39; color:#d6fbee;}
QTreeWidget::item:hover:!selected {background:#212c3a;}
QTreeWidget::branch:selected {background:#213b39;}
QTreeWidget::branch:hover:!selected {background:#212c3a;}
QFrame#library QLineEdit {padding:5px 10px;}
"""
EDITABLE = (".py", ".md", ".txt")
SELECTION = "application/x-gruve-library-selection"
CONTROL = 30
WIDTH, NARROW = 300, 264


def role_of(path, folder=False, processor=False):
    if folder:
        return "processor" if processor else "folder"
    if is_graph(path):
        return "graph"
    return {".py": "function", ".md": "prompt", ".txt": "prompt", ".action": "action"}.get(path.suffix, "file")


def rank(path, folder):
    """Inside a folder: the graph, its nodes, its prompts, everything else, then sub-folders."""
    order = 4 if folder else 0 if is_graph(path) else {".py": 1, ".md": 2, ".txt": 2}.get(path.suffix, 3)
    return order, path.name.casefold()


class Tree(QTreeWidget):
    moved = Signal(object, object)
    extending = False

    def __init__(self, title):
        super().__init__()
        self.setColumnCount(2)
        self.setHeaderHidden(True)
        self.header().setStretchLastSection(False)
        self.header().setMinimumSectionSize(8)
        self.header().setSectionResizeMode(0, QHeaderView.Stretch)
        self.header().setSectionResizeMode(1, QHeaderView.ResizeToContents)
        self.setAccessibleName(title)
        self.setIndentation(16)
        self.setIconSize(QSize(16, 16))
        self.setFont(font(13))
        self.setUniformRowHeights(True)
        self.setExpandsOnDoubleClick(False)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setTextElideMode(Qt.ElideMiddle)
        self.setMinimumWidth(80)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.items, self.root = {}, None

    def selection(self):
        return tuple(item for item in self.selectedItems() if getattr(item, "path", None))

    def mouseReleaseEvent(self, event):
        self.extending = bool(event.modifiers() & (Qt.ShiftModifier | Qt.ControlModifier))
        try:
            super().mouseReleaseEvent(event)
        finally:
            self.extending = False

    def startDrag(self, _):
        item = self.currentItem()
        chosen = self.selection()
        if not item or not chosen or any(not row.entry or row.entry.kind in ("Protected", "Link") for row in chosen):
            return
        drag = QDrag(self)
        payload = QMimeData()
        if len(chosen) == 1:
            payload.setData(MIME, str(chosen[0].path).encode())
        else:
            payload.setData(SELECTION, json.dumps([str(row.path) for row in chosen]).encode())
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
        while target is not None and getattr(target, "role", "") not in ("processor", "folder"):
            target = target.parent()
        if target is None or not target.entry:
            return
        if event.mimeData().hasFormat(SELECTION):
            paths = [Path(p) for p in json.loads(bytes(event.mimeData().data(SELECTION)))]
        elif event.mimeData().hasFormat(MIME):
            paths = [Path(bytes(event.mimeData().data(MIME)).decode())]
        else:
            return
        if all(p in self.items and self.items[p].entry for p in paths):
            self.moved.emit(tuple(self.items[p].entry for p in paths), target.path)
        event.acceptProposedAction()


class Sidebar(QFrame):
    action = Signal(str, object)
    switched = Signal(str)

    def __init__(self, page, reference, chat):
        super().__init__()
        self.page = page
        self.root = page.root
        self.setObjectName("library")
        self.setStyleSheet(STYLE)
        self.setMinimumWidth(NARROW)
        layout = box(self, vertical=True, gap=8, margin=10)
        self.tabs = Segmented([("files", GLYPHS["folder"] + "  Files"), ("docs", GLYPHS["book"] + "  Docs"),
                               ("chat", GLYPHS["chat"] + "  Chat")], "Left column")
        self.tabs.setFixedHeight(CONTROL)
        self.tabs.chosen.connect(self.tab)
        layout.addWidget(self.tabs)
        self.create = Button(GLYPHS["add"] + "  Post-processor", lambda: self.action.emit("new", None), "primary",
                             name="New post-processor")
        self.create.setToolTip("Create a folder with its graph and first function   Ctrl+Shift+N")
        self.node = Button(GLYPHS["add"] + "  Node", lambda: self.action.emit("node", self.node),
                           name="Add a node to the open post-processor")
        for button in (self.create, self.node):
            button.setFont(font(13, 600))
            button.setFixedHeight(CONTROL)
        row = box(gap=8)
        row.addWidget(self.create, 3)
        row.addWidget(self.node, 2)
        for button in (self.create, self.node):  # In the narrow column neither label may be cut.
            button.setStyleSheet("padding-left:6px; padding-right:6px")
            button.setMinimumWidth(button.fontMetrics().horizontalAdvance(button.text()) + 22)
        layout.addLayout(row)
        self.stack = QStackedWidget()
        layout.addWidget(self.stack, 1)
        folder = QWidget()
        self.pages = {"files": folder, "docs": reference, "chat": chat}
        for widget in self.pages.values():
            self.stack.addWidget(widget)
        column = box(folder, vertical=True, gap=8)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find file…   Ctrl K")
        self.search.setAccessibleName("Find a post-processor or file")
        self.search.setClearButtonEnabled(True)
        self.search.setFont(font(13))
        self.search.setFixedHeight(CONTROL)
        self.search.textChanged.connect(self.filter)
        column.addWidget(self.search)
        self.tree = tree = Tree("Post-processors and their files")
        tree.root = self.root
        tree.setSelectionMode(QAbstractItemView.ExtendedSelection)
        tree.setDragDropMode(QAbstractItemView.DragDrop)
        tree.setDefaultDropAction(Qt.CopyAction)
        tree.setDragEnabled(True)
        tree.setAcceptDrops(True)
        tree.itemClicked.connect(self.clicked)
        tree.itemActivated.connect(lambda item, _: self.activated(item))
        tree.customContextMenuRequested.connect(self.context_menu)
        tree.moved.connect(lambda old, new: self.action.emit("move", (old, new)))
        column.addWidget(tree, 1)
        column.addWidget(rule())
        self.summary = label("", 12, MUTED)
        self.summary.setMinimumWidth(1)
        self.summary.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.tidy = None  # Sits on the Loose files caption, beside the files it would move.
        column.addWidget(self.summary)
        self.loose = None
        self.opened = set()
        self.tab("files")

    def tab(self, key):
        self.tabs.show_choice(key)
        self.stack.setCurrentWidget(self.pages[key])
        self.switched.emit(key)

    def current(self):
        return self.tabs.key

    def find(self):
        self.tab("files")
        self.search.setFocus()
        self.search.selectAll()

    def add(self, parent, path, role, entry, *, badge="", tint=""):
        item = QTreeWidgetItem(parent, [path.name])
        item.path, item.role, item.entry = path, role, entry
        item.setToolTip(0, str(path.relative_to(self.root.parent)))
        if role in ("processor", "folder"):
            item.setIcon(0, glyph_icon("folder", GOLD, 16))
            if role == "processor":
                item.setFont(0, font(13, 600))
        elif entry is not None and entry.kind in ("Link", "Protected"):
            item.setIcon(0, glyph_icon("link" if entry.kind == "Link" else "lock", MUTED, 16))
        else:
            item.setIcon(0, file_icon(path))
        if badge:
            item.setText(1, badge + " ")
            item.setFont(1, font(11, 500))
            item.setForeground(1, QColor(tint))
            item.setTextAlignment(1, Qt.AlignRight | Qt.AlignVCenter)
        self.tree.items[path] = item
        return item

    def fill(self, entries, active, current=None):
        """Draw the library again. `active` is the folder or file that dictation uses now."""
        tree, root = self.tree, self.root
        prev = self.path()
        self.opened |= {path for path, item in tree.items.items() if item.isExpanded()}
        self.opened -= {path for path, item in tree.items.items() if item.childCount() and not item.isExpanded()}
        tree.clear()
        tree.items = {}
        known = {e.path: e for e in entries}
        drafts = {p: d for p, d in self.page.docs.items()
                  if (d.dirty or d.pending) and not d.readonly and p.is_relative_to(root)}
        paths = dict(known)
        for path in drafts:
            for part in (path, *path.parents):
                if part == root:
                    break
                paths.setdefault(part, None)
        folders = {p for p, e in paths.items() if (e.folder if e else p not in drafts)}
        processors = {p.parent for p in paths if is_graph(p)}
        unsaved = {part for path in drafts for part in (path, *path.parents)}
        children = {}
        for path in paths:
            children.setdefault(path.parent, []).append(path)

        def grow(parent, folder):
            for path in sorted(children.get(folder, ()), key=lambda p: rank(p, p in folders)):
                directory = path in folders
                if folder == root and not directory:
                    continue
                badge, tint = "", GOLD
                if path == active:
                    badge, tint = "in use", MINT
                if path in unsaved:
                    badge = GLYPHS["dot"] + ("  " + badge if badge else "")
                    tint = GOLD
                item = self.add(parent, path, role_of(path, directory, path in processors), paths[path],
                                badge=badge, tint=tint)
                if directory:
                    grow(item, path)
                    item.setExpanded(path in self.opened or bool(current and current.is_relative_to(path)))
                    if item.isExpanded():
                        item.setIcon(0, glyph_icon("open", GOLD, 16))

        grow(tree.invisibleRootItem(), root)
        loose = sorted((p for p in children.get(root, ()) if p not in folders), key=lambda p: rank(p, False))
        self.loose = None
        if loose:
            self.loose = caption = QTreeWidgetItem(tree, [""])
            caption.path = caption.entry = None
            caption.role = "caption"
            caption.setFlags(Qt.NoItemFlags)
            caption.setFirstColumnSpanned(True)
            title = label(f"LOOSE FILES  ·  {len(loose)}", 11, MUTED, 600)
            title.setFont(font(11, 600, 1.3))
            title.setToolTip("Top-level files from before every post-processor had its own folder")
            self.tidy = Button("Tidy up…", lambda: self.action.emit("tidy", None), "link", name="Tidy up loose files")
            self.tidy.setFont(font(12, 500))
            self.tidy.setFixedHeight(22)
            self.tidy.setStyleSheet("padding:0 2px")
            self.tidy.setToolTip("Preview moving each loose file into a post-processor folder. "
                                 "Nothing moves until you confirm.")
            strip = QWidget()
            strip.setStyleSheet("background:transparent")
            row = box(gap=6)
            row.setContentsMargins(0, 2, 4, 0)
            row.addWidget(title, 1)
            row.addWidget(self.tidy)
            strip.setLayout(row)
            tree.setItemWidget(caption, 0, strip)
            for path in loose:
                badge = "in use" if path == active else ""
                if path in unsaved:
                    badge = GLYPHS["dot"] + ("  " + badge if badge else "")
                self.add(tree.invisibleRootItem(), path, role_of(path), paths[path], badge=badge,
                         tint=GOLD if path in unsaved else MINT).loose = True
        count = len([p for p in processors if p.parent == root])
        words = [f"{count} post-processor{'s' if count != 1 else ''}"]
        if loose:
            words.append(f"{len(loose)} loose file{'s' if len(loose) != 1 else ''}")
        self.summary.setText(" · ".join(words))
        if not loose:
            self.tidy = None
        self.filter(self.search.text())
        self.reveal(prev if prev in tree.items else current)

    def path(self):
        item = self.tree.currentItem()
        return getattr(item, "path", None)

    def reveal(self, path):
        """Mark one row without opening it. A missing path clears the mark."""
        item = self.tree.items.get(path)
        blocked = self.tree.blockSignals(True)
        try:
            if item is None:
                self.tree.clearSelection()
                self.tree.setCurrentItem(None)
                return
            parent = item.parent()
            while parent is not None:
                parent.setExpanded(True)
                parent = parent.parent()
            self.tree.setCurrentItem(item, 0, QItemSelectionModel.ClearAndSelect | QItemSelectionModel.Rows)
            self.tree.scrollToItem(item)
        finally:
            self.tree.blockSignals(blocked)

    def filter(self, query):
        query = query.casefold().strip()
        visible = set()
        for path in self.tree.items:
            if query in path.name.casefold():
                visible.update((path, *path.parents))
        for path, item in self.tree.items.items():
            item.setHidden(path not in visible)
            if query and path in visible and item.childCount():
                item.setExpanded(True)
        if self.loose is not None:
            self.loose.setHidden(not any(getattr(self.tree.topLevelItem(i), "loose", False)
                                         and not self.tree.topLevelItem(i).isHidden()
                                         for i in range(self.tree.topLevelItemCount())))

    def clicked(self, item, column):
        if item is not self.loose:
            self.activated(item, browse=True)

    def activated(self, item, *, browse=False):
        if len(self.tree.selectedItems()) > 1 or self.tree.extending or not getattr(item, "path", None):
            return
        if item.role in ("processor", "folder"):
            # One click opens a folder and unfolds it. A second one on the open folder folds it.
            was = self.page.doc is not None and self.page.folder_of(self.page.doc.path) == item.path
            item.setExpanded(not item.isExpanded() if was or item.role == "folder" else True)
            item.setIcon(0, glyph_icon("open" if item.isExpanded() else "folder", GOLD, 16))
            if not was:
                self.action.emit("open", item.path)
        else:
            self.action.emit("browse" if browse else "open", item.path)

    def context_menu(self, point):
        tree = self.tree
        hit = tree.itemAt(point)
        if hit is self.loose:
            hit = None
        if hit is None:
            tree.clearSelection()
        elif not hit.isSelected():
            tree.setCurrentItem(hit, 0, QItemSelectionModel.ClearAndSelect | QItemSelectionModel.Rows)
        self.action.emit("menu", (tree.selection() if hit is not None else (), tree.viewport().mapToGlobal(point)))

    def keyboard_menu(self):
        item = self.tree.currentItem()
        if item is not None and getattr(item, "path", None):
            where = self.tree.viewport().mapToGlobal(self.tree.visualItemRect(item).bottomLeft())
            self.action.emit("menu", (self.tree.selection(), where))
