"""The left column: Files, Docs and Chat behind one switch, and the library tree.

The library is flat. Every top-level folder is one post-processor, and the file `main.graph.py`
in it is the graph. Older top-level files stay in a "Loose files" group until they are tidied up.
"""
import json
from pathlib import Path

from PySide6.QtCore import QItemSelectionModel, QMimeData, QRect, QSize, Qt, Signal
from PySide6.QtGui import QColor, QDrag
from PySide6.QtWidgets import (
    QAbstractItemView, QFrame, QLineEdit, QStackedWidget, QStyle, QStyledItemDelegate, QStyleOptionViewItem,
    QTreeWidget, QTreeWidgetItem, QWidget,
)

from ...post.files import is_graph
from ...shape.filters.stages import DRAWING
from .graph_canvas import MIME
from .graph_code import file_icon
from .theme import GLYPHS, GOLD, MINT, MUTED, VIOLET, Button, Segmented, box, font, glyph_icon, label

STYLE = """
QFrame#library {background:#19212d; border:1px solid #303e51; border-radius:10px;}
QTreeWidget {background:transparent; border:0; outline:none; padding:0; show-decoration-selected:1;}
QTreeWidget::item {padding:5px 0; border:0;}
QTreeWidget::item:selected {background:#213b39; color:#d6fbee;}
QTreeWidget::item:hover:!selected {background:#212c3a;}
QTreeWidget::branch {background:transparent; image:none; border-image:none;}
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
    if is_graph(path) or path.name == DRAWING:
        return "graph"
    return {".py": "function", ".md": "prompt", ".txt": "prompt", ".action": "action"}.get(path.suffix, "file")


def rank(path, folder):
    """Inside a folder: the graph, its nodes, its prompts, everything else, then sub-folders."""
    order = 4 if folder else 0 if is_graph(path) or path.name == DRAWING else {".py": 1, ".md": 2, ".txt": 2}.get(path.suffix, 3)
    return order, path.name.casefold()


class Rows(QStyledItemDelegate):
    """A row's state sits at its right edge: a gold dot for unsaved work, and what dictation uses.

    Only a row that has a state gives up room for it, so every other name keeps the full width.
    """

    def paint(self, painter, option, index):
        tree = self.parent()
        item = tree.itemFromIndex(index)
        used, unsaved = getattr(item, "used", False), getattr(item, "unsaved", False)
        view = QStyleOptionViewItem(option)
        self.initStyleOption(view, index)
        style = view.widget.style()
        style.drawPrimitive(QStyle.PE_PanelItemViewItem, view, painter, view.widget)
        small = font(11, 500)
        words = GLYPHS["check"] if tree.brief else "in use"
        painter.save()
        painter.setFont(small)
        wide = (painter.fontMetrics().horizontalAdvance(words) + 10 if used else 0) + (15 if unsaved else 0)
        painter.restore()
        if wide:
            view.rect = view.rect.adjusted(0, 0, -wide - 2, 0)
        style.drawControl(QStyle.CE_ItemViewItem, view, painter, view.widget)
        painter.save()
        painter.setFont(small)
        area = QRect(option.rect)
        if used:
            painter.setPen(QColor(MINT))
            painter.drawText(area.adjusted(0, 0, -8, 0), Qt.AlignRight | Qt.AlignVCenter, words)
            area.setRight(area.right() - painter.fontMetrics().horizontalAdvance(words) - 10)
        if unsaved:
            painter.setFont(font(8))
            painter.setPen(QColor(GOLD))
            painter.drawText(area.adjusted(0, 0, -8, 0), Qt.AlignRight | Qt.AlignVCenter, GLYPHS["dot"])
        if item is tree.marked:  # The row that a context menu is about. It is not selected and nothing opened.
            painter.setPen(QColor("#4b9682"))
            painter.setBrush(Qt.NoBrush)
            painter.drawRect(QRect(0, option.rect.top(), tree.viewport().width() - 1, option.rect.height() - 1))
        painter.restore()


class Tree(QTreeWidget):
    moved = Signal(object, object)
    extending = False

    def __init__(self, title):
        super().__init__()
        self.setColumnCount(1)
        self.setHeaderHidden(True)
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
        self.setItemDelegate(Rows(self))
        self.items, self.root = {}, None
        self.marked, self.brief = None, False

    def drawBranches(self, painter, rect, index):
        """One caret for every row that unfolds, in the same place whether or not the row is selected."""
        super().drawBranches(painter, rect, index)
        item = self.itemFromIndex(index)
        if item is not None and item.childCount():
            painter.save()
            painter.setFont(font(11))
            painter.setPen(QColor(MUTED))
            painter.drawText(QRect(rect.right() - 15, rect.top(), 16, rect.height()), Qt.AlignCenter,
                             GLYPHS["down" if item.isExpanded() else "right"])
            painter.restore()

    def drawRow(self, painter, option, index):
        item = self.itemFromIndex(index)
        if getattr(item, "role", "") != "space":  # The room under the last row is not a row. Nothing is drawn there.
            super().drawRow(painter, option, index)

    def mousePressEvent(self, event):
        # A right-click asks about a row. It does not choose it, so the green row stays the open file.
        if event.button() == Qt.RightButton:
            event.accept()
            return
        super().mousePressEvent(event)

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
        self.tabs = Segmented([("files", GLYPHS["folder"] + "  Files"), ("nodes", "Nodes"), ("docs", GLYPHS["book"] + "  Docs"),
                               ("chat", GLYPHS["chat"] + "  Chat")], "Left column")
        self.tabs.setFixedHeight(CONTROL)
        self.tabs.chosen.connect(self.tab)
        layout.addWidget(self.tabs)
        self.stack = QStackedWidget()
        layout.addWidget(self.stack, 1)
        folder = QWidget()
        self.pages = {"files": folder, "docs": reference, "chat": chat}
        for widget in self.pages.values():
            self.stack.addWidget(widget)
        self.titles = {key: button.text() for key, button in self.tabs.buttons.items()}
        self.tabs.buttons["nodes"].hide()  # Only a graph made of nodes has a use for it.
        column = box(folder, vertical=True, gap=8)
        # Creating belongs to Files. Chat creates by conversation, and Docs creates nothing.
        self.create = Button(GLYPHS["add"] + "  Post-processor", lambda: self.action.emit("new", None),
                             name="New post-processor")
        self.create.setToolTip("Create a folder with its graph and first function   Ctrl+Shift+N")
        self.node = Button(GLYPHS["add"] + "  Node", lambda: self.action.emit("node", self.node),
                           name="Add a node to the open post-processor")
        row = box(gap=8)
        row.addWidget(self.create, 3)
        row.addWidget(self.node, 2)
        for button in (self.create, self.node):  # In the narrow column neither label may be cut.
            button.setFont(font(13, 600))
            button.setFixedHeight(CONTROL)
            button.setStyleSheet("padding-left:6px; padding-right:6px")
            button.setMinimumWidth(button.fontMetrics().horizontalAdvance(button.text()) + 22)
        column.addLayout(row)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find file…   Ctrl K")
        self.search.setAccessibleName("Find a post-processor or file")
        self.search.setClearButtonEnabled(True)
        self.search.setFont(font(13))
        self.search.setFixedHeight(CONTROL)
        self.search.textChanged.connect(self.filter)
        column.addWidget(self.search)
        self.tree = tree = Tree("Post-processors and their files")
        tree.currentItemChanged.connect(
            lambda *_: hasattr(self.page, "sidebar") and not self.page.departed and self.page.show_keys())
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
        # With nothing to list, the New sheet is already open on the right, and Chat is one link away.
        self.nothing = label("No post-processors yet. Name your first one on the right, or "
                             f'<a href="chat" style="color:{MINT}; text-decoration:none">describe it in Chat</a>.',
                             12, MUTED, wrap=True)
        self.nothing.setTextFormat(Qt.RichText)
        self.nothing.setFocusPolicy(Qt.TabFocus)
        self.nothing.setTextInteractionFlags(Qt.LinksAccessibleByMouse | Qt.LinksAccessibleByKeyboard)
        self.nothing.setAccessibleName("No post-processors yet. Name your first one on the right, or describe it in Chat.")
        self.nothing.linkActivated.connect(lambda _: page.describe_in_chat())
        self.nothing.setAlignment(Qt.AlignTop | Qt.AlignLeft)
        self.nothing.setContentsMargins(4, 2, 4, 0)
        column.addWidget(self.nothing, 1)
        self.tidy = None  # Sits on the Loose files row, beside the files it would move.
        self.loose = None
        self.loose_open = True
        self.opened = set()
        self.tab("files")

    def tab(self, key):
        self.tabs.show_choice(key)
        self.stack.setCurrentWidget(self.pages[key])
        self.switched.emit(key)

    def current(self):
        return self.tabs.key

    def add_nodes(self, palette):
        self.pages["nodes"] = palette
        self.stack.addWidget(palette)

    def show_nodes(self, shown):
        """The Nodes tab comes and goes with a graph made of nodes."""
        button = self.tabs.buttons["nodes"]
        for key, other in self.tabs.buttons.items():  # Four words fit, and four words with pictures do not.
            other.setText(self.titles[key].split()[-1] if shown else self.titles[key])
        if shown and button.isHidden():
            button.show()
            self.tab("nodes")
        elif not shown and not button.isHidden():
            button.hide()
            if self.current() == "nodes":
                self.tab("files")

    def find(self):
        self.tab("files")
        self.search.setFocus()
        self.search.selectAll()

    def add(self, parent, path, role, entry, *, used=False, unsaved=False):
        item = QTreeWidgetItem(parent, [path.name])
        item.path, item.role, item.entry = path, role, entry
        item.used, item.unsaved = used, unsaved
        item.badge = "in use" if used else ""
        item.setToolTip(0, str(path.relative_to(self.root.parent)) + ("   ·   in use for dictation" if used else "")
                        + ("   ·   unsaved" if unsaved else ""))
        if role == "processor":
            item.setIcon(0, glyph_icon("graph", VIOLET, 16))
        elif role == "folder":
            item.setIcon(0, glyph_icon("folder", GOLD, 16))
        elif entry is not None and entry.kind in ("Link", "Protected"):
            item.setIcon(0, glyph_icon("link" if entry.kind == "Link" else "lock", MUTED, 16))
        else:
            item.setIcon(0, file_icon(path))
        self.tree.items[path] = item
        return item

    def show_open(self, folder):
        """Bold means one thing: this is the post-processor, or folder, that is open on the right."""
        self.open_folder = folder
        for path, item in self.tree.items.items():
            if path.parent == self.root and item.role in ("processor", "folder"):
                item.setFont(0, font(13, 700 if path == folder else 400))

    def fill(self, entries, active, current=None):
        """Draw the library again. `active` is the folder or file that dictation uses now."""
        tree, root = self.tree, self.root
        prev = self.path()
        self.opened |= {path for path, item in tree.items.items() if item.isExpanded()}
        self.opened -= {path for path, item in tree.items.items() if item.childCount() and not item.isExpanded()}
        if self.loose is not None:
            self.loose_open = self.loose.isExpanded()
        tree.marked = None
        tree.brief = self.page.small()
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
        drawn = {p.parent for p in paths if p.name == DRAWING}
        paths = {p: e for p, e in paths.items() if not (is_graph(p) and p.parent in drawn)}  # Made from the drawing.
        unsaved = {part for path in drafts for part in (path, *path.parents)}
        opened = next((part for part in (current, *current.parents) if part.parent == root), None) \
            if current and current.is_relative_to(root) and current != root else None
        children = {}
        for path in paths:
            children.setdefault(path.parent, []).append(path)

        def grow(parent, folder):
            for path in sorted(children.get(folder, ()), key=lambda p: rank(p, p in folders)):
                directory = path in folders
                if folder == root and not directory:
                    continue
                item = self.add(parent, path, role_of(path, directory, path in processors), paths[path],
                                used=path == active, unsaved=path in unsaved)
                if directory:
                    grow(item, path)
                    item.setExpanded(path in self.opened or bool(current and current.is_relative_to(path)))

        grow(tree.invisibleRootItem(), root)
        loose = sorted((p for p in children.get(root, ()) if p not in folders), key=lambda p: rank(p, False))
        self.loose = self.tidy = None
        if loose:
            # Files from before every post-processor had a folder. With none left, the group is gone.
            self.loose = group = QTreeWidgetItem(tree, [""])
            group.path = group.entry = None
            group.role = "group"
            group.setFlags(Qt.ItemIsEnabled)
            # In a narrow pane the heading gives up a word, so the action can keep all of its own.
            title = label(f"Loose ({len(loose)})" if tree.brief else f"Loose files ({len(loose)})", 12, MUTED, 600)
            title.setToolTip("Top-level files from before every post-processor had its own folder")
            self.tidy = Button("Sort into folders…", lambda: self.action.emit("tidy", None), "link",
                               name="Sort loose files into folders")
            self.tidy.setFont(font(12, 500))
            self.tidy.setFixedHeight(22)
            self.tidy.setStyleSheet("padding:0 2px")
            self.tidy.setToolTip("Preview moving each loose file into a post-processor folder. "
                                 "Nothing moves until you confirm.")
            strip = QWidget()
            strip.setStyleSheet("background:transparent")
            row = box(gap=6)
            row.setContentsMargins(2, 0, 4, 0)
            row.addWidget(title, 1, Qt.AlignVCenter)
            row.addWidget(self.tidy, 0, Qt.AlignVCenter)
            strip.setLayout(row)
            tree.setItemWidget(group, 0, strip)
            for path in loose:
                self.add(group, path, role_of(path), paths[path], used=path == active,
                         unsaved=path in unsaved).loose = True
            group.setExpanded(self.loose_open or bool(current and current in loose))
        # Room under the last row, so the menu of the library itself always has somewhere to open.
        space = QTreeWidgetItem(tree, [""])
        space.path = space.entry = None
        space.role = "space"
        space.setFlags(Qt.NoItemFlags)
        self.nothing.setVisible(not paths)
        tree.setVisible(bool(paths))
        self.filter(self.search.text())
        self.show_open(getattr(self, "open_folder", None) or opened)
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
            group = self.loose
            group.setHidden(all(group.child(i).isHidden() for i in range(group.childCount())))
            if query and not group.isHidden():
                group.setExpanded(True)

    def clicked(self, item, column):
        if item is self.loose:
            item.setExpanded(not item.isExpanded())
            self.loose_open = item.isExpanded()
        elif getattr(item, "path", None):
            self.activated(item, browse=True)

    def activated(self, item, *, browse=False):
        if len(self.tree.selectedItems()) > 1 or self.tree.extending or not getattr(item, "path", None):
            return
        if item.role in ("processor", "folder"):
            # One click opens a folder and unfolds it. A second one on the open folder folds it.
            was = self.page.doc is not None and self.page.folder_of(self.page.doc.path) == item.path
            item.setExpanded(not item.isExpanded() if was or item.role == "folder" else True)
            if not was:
                self.action.emit("open", item.path)
        else:
            self.action.emit("browse" if browse else "open", item.path)

    def context_menu(self, point):
        """A menu is about the row under the pointer. That row is outlined, not selected, and nothing opens."""
        tree = self.tree
        hit = tree.itemAt(point)
        where = tree.viewport().mapToGlobal(point)
        if hit is not None and hit.role == "space":
            hit = None
        if hit is self.loose:
            self.action.emit("menu", ("loose", where))
            return
        rows = () if hit is None else tree.selection() if hit.isSelected() else (hit,)
        self.mark(hit if hit is not None and not hit.isSelected() else None)
        self.action.emit("menu", (rows, where))

    def mark(self, item=None):
        self.tree.marked = item
        self.tree.viewport().update()
        self.page.show_keys()

    def keyboard_menu(self):
        item = self.tree.currentItem()
        if item is not None and getattr(item, "path", None):
            where = self.tree.viewport().mapToGlobal(self.tree.visualItemRect(item).bottomLeft())
            self.action.emit("menu", (self.tree.selection(), where))
