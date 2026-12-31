"""Every kind of node, by group, to drag onto the canvas. And the small search box that opens at the pointer."""
from __future__ import annotations

from PySide6.QtCore import QEvent, QPoint, Qt, QTimer, Signal
from PySide6.QtWidgets import (
    QApplication, QFrame, QLineEdit, QListWidget, QListWidgetItem, QTreeWidget, QTreeWidgetItem, QWidget,
)

from .theme import MUTED, Button, box, font, glyph_icon, label
from .visual_canvas import GREY, GROUPS, about_spec

ORDER = ["Mine", "Values", "Text", "Conversation", "Models", "Files", "Output", "Logic", "Lists", "Dictionaries", "JSON", "Numbers", "Time"]
TITLES = {"Mine": "My nodes"}


def ranked(specs, query=""):
    """The kinds that match, the best first. Words may stand in any order."""
    words = query.casefold().split()
    found = []
    for spec in specs:
        name = f"{spec.title} {spec.id.replace('_', ' ')}".casefold()
        whole = f"{name} {spec.group} {spec.doc}".casefold()
        if all(word in whole for word in words):
            score = (0 if words and name.startswith(words[0]) else 1 if all(word in name for word in words) else 2) if words else 0
            place = ORDER.index(spec.group) if spec.group in ORDER else len(ORDER)
            found.append((score, place, 0 if words else 1, spec))
    found.sort(key=lambda row: row[:3])
    return [row[3] for row in found]


def picture(spec):
    return glyph_icon("graph" if spec.flow is not None else "function", GROUPS.get(spec.group, GREY), 16)


class Tree(QTreeWidget):
    """Rows that can be dragged. The drag is drawn by the editor, so it looks the same everywhere."""
    dragged = Signal(str, QPoint)
    dropped = Signal(str, QPoint)
    hovered = Signal(object)

    def __init__(self):
        super().__init__()
        self.setHeaderHidden(True)
        self.setIndentation(14)
        self.setMouseTracking(True)
        self.setFont(font(13))
        self.setAccessibleName("Nodes")
        self.setVerticalScrollMode(QTreeWidget.ScrollPerPixel)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.start = self.carried = None

    def kind(self, item):
        return item.data(0, Qt.UserRole) if item else None

    def mousePressEvent(self, event):
        super().mousePressEvent(event)
        item = self.itemAt(event.position().toPoint())
        self.start = (event.globalPosition().toPoint(), self.kind(item)) if event.button() == Qt.LeftButton and self.kind(item) else None
        if item and not self.kind(item) and event.button() == Qt.LeftButton:
            item.setExpanded(not item.isExpanded())

    def mouseMoveEvent(self, event):
        point = event.globalPosition().toPoint()
        if self.start and event.buttons() & Qt.LeftButton:
            if self.carried or (point - self.start[0]).manhattanLength() >= QApplication.startDragDistance():
                self.carried = self.start[1]
                self.dragged.emit(self.carried, point)
            return
        self.hovered.emit(self.itemAt(event.position().toPoint()))
        super().mouseMoveEvent(event)

    def mouseReleaseEvent(self, event):
        carried, self.start, self.carried = self.carried, None, None
        if carried:
            self.dropped.emit(carried, event.globalPosition().toPoint())
        else:
            super().mouseReleaseEvent(event)

    def leaveEvent(self, event):
        self.hovered.emit(None)
        super().leaveEvent(event)


class Palette(QWidget):
    """The list on the left. A click shows what a node is, a drag or a double click puts it on the canvas."""
    chosen = Signal(str)
    dragged = Signal(str, QPoint)
    dropped = Signal(str, QPoint)
    fresh = Signal()
    opened = Signal(str)
    asked = Signal(str, QPoint)
    about = Signal(object, object)  # A kind of node and the place of its row, or None.

    def __init__(self):
        super().__init__()
        column = box(self, vertical=True, gap=8)
        self.new = Button("New node of your own…", self.fresh.emit, name="New node of your own")
        self.new.setToolTip("Build a node out of other nodes, and use it in any graph.")
        self.new.setFont(font(13, 600))
        self.new.setFixedHeight(30)
        column.addWidget(self.new)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find a node…")
        self.search.setAccessibleName("Find a node")
        self.search.setClearButtonEnabled(True)
        self.search.setFont(font(13))
        self.search.setFixedHeight(30)
        self.search.textChanged.connect(self.filter)
        self.search.installEventFilter(self)
        column.addWidget(self.search)
        self.tree = Tree()
        column.addWidget(self.tree, 1)
        self.none = label("No node has these words.", 12, MUTED, wrap=True)
        self.none.hide()
        column.addWidget(self.none)
        self.tree.dragged.connect(self.dragged)
        self.tree.dropped.connect(self.dropped)
        self.tree.itemActivated.connect(lambda item, _: self.tree.kind(item) and self.chosen.emit(self.tree.kind(item)))
        self.tree.customContextMenuRequested.connect(self.menu)
        self.tree.hovered.connect(self.hover)
        self.tree.itemClicked.connect(lambda item, _: self.show_card(item))
        self.wait = QTimer(self, singleShot=True, interval=450)
        self.wait.timeout.connect(lambda: self.show_card(self.over))
        self.over = None
        self.specs, self.shut = {}, {"Dictionaries", "JSON", "Numbers", "Time", "Advanced", "Lists", "Logic"}
        self.tree.itemExpanded.connect(lambda item: self.note(item, True))
        self.tree.itemCollapsed.connect(lambda item: self.note(item, False))
        self.filling = False

    def note(self, item, is_open):
        if not self.filling and not self.search.text() and not self.tree.kind(item):
            (self.shut.discard if is_open else self.shut.add)(item.data(0, Qt.UserRole + 1))

    def fill(self, specs):
        self.specs = specs
        self.filter()

    def filter(self, *_):
        query = self.search.text().strip()
        self.filling = True
        self.tree.clear()
        groups = {}
        found = ranked(self.specs.values(), query)
        if not query and not any(spec.group == "Mine" for spec in found):
            head = self.head("Mine")
            row = QTreeWidgetItem(head, ["Nodes you save appear here"])
            row.setForeground(0, Qt.gray)
            row.setFlags(Qt.ItemIsEnabled)
            head.setExpanded(True)
            groups["Mine"] = head
        for spec in found:
            head = groups.get(spec.group)
            if head is None:
                head = groups[spec.group] = self.head(spec.group)
            row = QTreeWidgetItem(head, [spec.title])
            row.setData(0, Qt.UserRole, spec.id)
            row.setIcon(0, picture(spec))
        for group, head in groups.items():
            head.setExpanded(bool(query) or group not in self.shut)
        self.filling = False
        self.none.setVisible(bool(query) and not found)
        if query and found:
            self.tree.setCurrentItem(self.tree.topLevelItem(0).child(0))

    def head(self, group):
        head = QTreeWidgetItem(self.tree, [TITLES.get(group, group)])
        head.setData(0, Qt.UserRole + 1, group)
        head.setFont(0, font(12, 700))
        head.setForeground(0, Qt.lightGray)
        head.setFlags(Qt.ItemIsEnabled)
        return head

    def eventFilter(self, watched, event):
        if event.type() == QEvent.KeyPress:
            if event.key() == Qt.Key_Down:
                self.tree.setFocus()
                return True
            if event.key() in (Qt.Key_Return, Qt.Key_Enter) and (kind := self.tree.kind(self.tree.currentItem())):
                self.chosen.emit(kind)
                return True
            if event.key() == Qt.Key_Escape and self.search.text():
                self.search.clear()
                return True
        return super().eventFilter(watched, event)

    def hover(self, item):
        if item is not self.over:
            self.over = item
            self.about.emit(None, None)
            self.wait.start() if item and self.tree.kind(item) else self.wait.stop()

    def show_card(self, item):
        try:
            kind = self.tree.kind(item)
        except RuntimeError:  # The list was filled again meanwhile.
            return
        if kind in self.specs and self.isVisible():
            area = self.tree.visualItemRect(item)
            area.moveTopLeft(self.tree.viewport().mapToGlobal(area.topLeft()))
            self.about.emit(self.specs[kind], area)

    def menu(self, point):
        item = self.tree.itemAt(point)
        if kind := self.tree.kind(item):
            self.about.emit(None, None)
            self.asked.emit(kind, self.tree.viewport().mapToGlobal(point))


class Finder(QFrame):
    """Type a few letters and press Enter. It opens where the pointer is, for a new node there."""
    chosen = Signal(str)
    closed = Signal()

    def __init__(self, parent):
        super().__init__(parent)
        self.setObjectName("finder")
        self.setStyleSheet("QFrame#finder {background:#17202c; border:1px solid #5a6f8d; border-radius:10px;}"
                           "QListWidget {background:transparent; border:0; padding:0;}")
        column = box(self, vertical=True, gap=6, margin=9)
        self.title = label("", 11, MUTED, 600)
        column.addWidget(self.title)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find a node…")
        self.search.setAccessibleName("Find a node to add here")
        self.search.setFont(font(13))
        self.search.textChanged.connect(self.filter)
        self.search.installEventFilter(self)
        column.addWidget(self.search)
        self.list = QListWidget()
        self.list.setFont(font(13))
        self.list.setMouseTracking(True)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.list.itemClicked.connect(self.take)
        self.list.itemEntered.connect(lambda item: self.list.setCurrentItem(item))
        column.addWidget(self.list, 1)
        self.setFixedSize(330, 380)
        self.specs = []
        self.hide()

    def open(self, pos, specs, title):
        self.specs = list(specs)
        self.title.setText(title)
        self.search.clear()
        self.filter()
        whole = self.parentWidget().rect()
        self.move(max(6, min(pos.x(), whole.width() - self.width() - 6)), max(6, min(pos.y(), whole.height() - self.height() - 6)))
        self.show()
        self.raise_()
        self.search.setFocus()

    def filter(self, *_):
        self.list.clear()
        for spec in ranked(self.specs, self.search.text()):
            row = QListWidgetItem(picture(spec), spec.title)
            row.setData(Qt.UserRole, spec.id)
            row.setToolTip(about_spec(spec)[2])
            self.list.addItem(row)
        self.list.setCurrentRow(0)

    def take(self, item):
        if item:
            kind = item.data(Qt.UserRole)
            self.hide()
            self.chosen.emit(kind)

    def shut(self):
        if self.isVisible():
            self.hide()
            self.closed.emit()

    def eventFilter(self, watched, event):
        if event.type() == QEvent.KeyPress:
            row = self.list.currentRow()
            if event.key() in (Qt.Key_Down, Qt.Key_Up):
                self.list.setCurrentRow(max(0, min(self.list.count() - 1, row + (1 if event.key() == Qt.Key_Down else -1))))
                return True
            if event.key() in (Qt.Key_Return, Qt.Key_Enter):
                self.take(self.list.currentItem())
                return True
            if event.key() == Qt.Key_Escape:
                self.shut()
                return True
        elif event.type() == QEvent.FocusOut and QApplication.focusWidget() is not self.list:
            QTimer.singleShot(120, self, lambda: None if self.search.hasFocus() or self.list.hasFocus() else self.shut())
        return super().eventFilter(watched, event)


__all__ = ["Finder", "Palette", "ranked"]
