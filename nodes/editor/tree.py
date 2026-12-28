"""The files as they are on the disk, each with its functions, and below them the functions of the library."""
from collections import namedtuple
import json

from PySide6.QtCore import QMimeData, QPoint, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QDrag, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QHeaderView, QLineEdit, QListWidget, QListWidgetItem, QTreeWidget, \
    QTreeWidgetItem, QVBoxLayout, QWidget

from .canvas import FUNCTION
from .choices import TEXTS, describe_inputs, explain
from .look import FAINT, GOLD, INK, MINT, MUTED, RED, SKY, VIOLET, font, name

# What a row stands for. `kind` is 'folder', 'file' or 'function'. `function` is its name, or ''.
Row = namedtuple("Row", "kind path function", defaults=("",))
FILE = "application/x-gruve-file"  # What is dragged from one folder to another: a path.
DATA, PROBLEM = Qt.UserRole, Qt.UserRole + 1


def make_icon(shape, color):
    """A small drawn mark, so that no icon theme or font is needed."""
    pixmap = QPixmap(32, 32)
    pixmap.fill(Qt.transparent)
    pixmap.setDevicePixelRatio(2)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.Antialiasing)
    painter.setPen(QPen(QColor(color), 1.4, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin))
    if shape == "folder":
        painter.drawPolyline([QPoint(2, 12), QPoint(2, 4), QPoint(6, 4), QPoint(8, 6), QPoint(14, 6), QPoint(14, 12),
                              QPoint(2, 12)])
    elif shape == "text":
        painter.drawRoundedRect(QRectF(3.5, 2.5, 9, 11), 1.5, 1.5)
        for y in (6, 8, 10):
            painter.drawLine(QPoint(6, y), QPoint(10, y))
    elif shape == "graph":
        painter.drawLine(QPoint(5, 8), QPoint(11, 8))
        painter.setBrush(QColor(color))
        painter.drawEllipse(QPoint(4, 8), 2, 2)
        painter.drawEllipse(QPoint(12, 8), 2, 2)
    elif shape == "effect":
        painter.setBrush(QColor(color))
        painter.drawPolygon([QPoint(5, 4), QPoint(12, 8), QPoint(5, 12)])
    else:
        if shape == "function":
            painter.setBrush(QColor(color))
        painter.drawEllipse(QRectF(5, 5, 6, 6))
    painter.end()
    return QIcon(pixmap)


class Icons:
    """Made once there is an application, and only once."""
    SHAPES = {"folder": ("folder", MUTED), "post-processor": ("graph", MINT), "python": ("python", MUTED),
              "text": ("text", SKY), "other": ("text", FAINT), "function": ("function", MINT),
              "graph": ("graph", VIOLET), "effect": ("effect", GOLD), "class": ("python", SKY)}
    made = {}

    @classmethod
    def get(cls, kind, *, is_bad=False):
        if (kind, is_bad) not in cls.made:
            shape, color = cls.SHAPES[kind]
            cls.made[kind, is_bad] = make_icon(shape, RED if is_bad else color)
        return cls.made[kind, is_bad]


def make_function_data(path, function):
    data = QMimeData()
    data.setData(FUNCTION, json.dumps({"path": str(path), "name": function}).encode())
    data.setText(function)
    return data


class FileTree(QTreeWidget):
    chosen = Signal(object)            # A Row that somebody clicked or went to.
    menu_wanted = Signal(object, QPoint)  # A Row, or None beside all of them.
    moved = Signal(str, str)           # A path, and the folder that it was dropped on.
    delete_wanted = Signal(object)
    rename_wanted = Signal(object)

    def __init__(self):
        super().__init__()
        name(self, "Files")
        self.setColumnCount(2)
        self.setHeaderHidden(True)
        self.header().setStretchLastSection(False)
        self.header().setSectionResizeMode(0, QHeaderView.Stretch)
        self.header().setSectionResizeMode(1, QHeaderView.ResizeToContents)
        self.header().setMinimumSectionSize(8)
        self.setIndentation(16)
        self.setFont(font(13))
        self.setUniformRowHeights(True)
        self.setExpandsOnDoubleClick(True)
        self.setDragEnabled(True)
        self.setAcceptDrops(True)
        self.setDragDropMode(QAbstractItemView.DragDrop)
        self.setDropIndicatorShown(False)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.shown, self.is_filling = None, False
        self.closed, self.opened = set(), set()  # What somebody folded or unfolded by hand.
        self.itemCollapsed.connect(lambda item: self._note_fold(item, False))
        self.itemExpanded.connect(lambda item: self._note_fold(item, True))
        self.itemClicked.connect(lambda item, _: self.chosen.emit(item.data(0, DATA)))
        self.itemActivated.connect(lambda item, _: self.chosen.emit(item.data(0, DATA)))

    def _note_fold(self, item, is_open):
        if not self.is_filling:
            path = item.data(0, DATA).path
            (self.opened if is_open else self.closed).add(path)
            (self.closed if is_open else self.opened).discard(path)

    def fill(self, entries, marks, current=None):
        """Show the entries of the folder. `marks` says what stands at the right of a path."""
        state = entries, marks
        if state != self.shown:
            chosen = self.currentItem().data(0, DATA) if self.currentItem() else None
            top = self.verticalScrollBar().value()
            self.is_filling = True
            self.clear()
            self._add(self.invisibleRootItem(), entries, marks)
            self.shown, self.is_filling = state, False
            self.verticalScrollBar().setValue(top)
            self.select(chosen)

    def _add(self, parent, entries, marks):
        for entry in entries:
            item = QTreeWidgetItem(parent, [entry.path.rpartition("/")[2], marks.get(entry.path, "")])
            item.setData(0, DATA, Row("folder" if entry.kind == "folder" else "file", entry.path))
            item.setIcon(0, Icons.get(entry.kind, is_bad=bool(entry.problem)))
            item.setForeground(0, QColor(RED if entry.problem else INK if entry.kind == "post-processor" else MUTED))
            item.setForeground(1, QColor(MINT if "in use" in marks.get(entry.path, "") else GOLD))
            item.setToolTip(0, entry.problem or entry.path)
            item.setData(0, PROBLEM, entry.problem or None)
            self._add(item, entry.items, marks)
            for function in entry.functions:
                row = QTreeWidgetItem(item, [function.name])
                row.setData(0, DATA, Row("function", entry.path, function.name))
                row.setIcon(0, Icons.get(function.kind))
                row.setForeground(0, QColor(MUTED))
                row.setToolTip(0, function.doc.partition("\n")[0] or f"{entry.path}, line {function.line}")
            item.setExpanded(entry.path in self.opened or entry.kind == "folder" and entry.path not in self.closed)

    def each(self, item=None):
        item = item or self.invisibleRootItem()
        for index in range(item.childCount()):
            yield item.child(index)
            yield from self.each(item.child(index))

    def select(self, row, *, reveals=False):
        """Mark a row without telling anybody."""
        for item in self.each():
            if row and item.data(0, DATA) == row:
                parent = item.parent()
                hidden = parent and not parent.isExpanded()
                if hidden and not reveals:
                    item = parent
                elif hidden:
                    parent.setExpanded(True)
                self.setCurrentItem(item)
                return
        self.setCurrentItem(None)

    # The mouse and the keys -------------------------------------------------------------------

    def contextMenuEvent(self, event):
        item = self.itemAt(event.pos())
        if item:
            self.setCurrentItem(item)
        else:
            self.setCurrentItem(None)
        self.menu_wanted.emit(item.data(0, DATA) if item else None, event.globalPos())

    def mousePressEvent(self, event):
        super().mousePressEvent(event)
        if not self.itemAt(event.position().toPoint()):
            self.setCurrentItem(None)

    def keyPressEvent(self, event):
        row = self.currentItem().data(0, DATA) if self.currentItem() else None
        if event.key() == Qt.Key_Delete and row:
            self.delete_wanted.emit(row)
        elif event.key() == Qt.Key_F2 and row:
            self.rename_wanted.emit(row)
        else:
            super().keyPressEvent(event)
            if event.key() in (Qt.Key_Up, Qt.Key_Down) and self.currentItem():
                self.chosen.emit(self.currentItem().data(0, DATA))

    def startDrag(self, actions):
        item = self.currentItem()
        if not item:
            return
        row = item.data(0, DATA)
        drag = QDrag(self)
        if row.kind == "function":
            drag.setMimeData(make_function_data(row.path, row.function))
        else:
            drag.setMimeData(self._make_file_data(item, row))
        drag.exec(Qt.CopyAction | Qt.MoveAction, Qt.CopyAction)

    @staticmethod
    def _make_file_data(item, row):
        """A file can go into another folder, and onto the canvas if there is something in it for a node."""
        functions = [item.child(index).text(0) for index in range(item.childCount())] if row.kind == "file" else []
        name = "process" if "process" in functions else "prompt" if row.path.endswith(TEXTS) else None
        data = make_function_data(row.path, name) if name else QMimeData()
        data.setData(FILE, row.path.encode())
        return data

    def _find_target(self, point):
        item = self.itemAt(point)
        if not item:
            return ""
        row = item.data(0, DATA)
        return row.path if row.kind == "folder" else row.path.rpartition("/")[0]

    def dragEnterEvent(self, event):
        if event.mimeData().hasFormat(FILE):
            event.acceptProposedAction()

    def dragMoveEvent(self, event):
        event.setAccepted(event.mimeData().hasFormat(FILE))

    def dropEvent(self, event):
        path = event.mimeData().data(FILE).data().decode()
        event.acceptProposedAction()
        self.moved.emit(path, self._find_target(event.position().toPoint()))


class FunctionList(QWidget):
    """The functions that every post-processor can use, with what they take and what they are for."""
    chosen = Signal(str)     # Show this one.
    doubled = Signal(str)    # The second click on the one that was chosen just now.
    added = Signal(str)      # Put this one into the graph.
    menu_wanted = Signal(str, QPoint)  # For this one, at a place on the screen.

    def __init__(self, functions, path):
        super().__init__()
        self.functions, self.path = functions, path
        self.search = name(QLineEdit(), "Search the library")
        self.search.setPlaceholderText("Search the library")
        self.search.setClearButtonEnabled(True)
        self.search.setFont(font(13))
        self.search.textChanged.connect(self.fill)
        self.list = _DraggedList(self)
        name(self.list, "Library")
        self.list.itemClicked.connect(lambda item: self.chosen.emit(item.data(DATA)))
        self.list.itemDoubleClicked.connect(lambda item: self.doubled.emit(item.data(DATA)))
        self.search.returnPressed.connect(lambda: self.list.count() and self.added.emit(self.list.item(0).data(DATA)))
        column = QVBoxLayout(self)
        column.setContentsMargins(0, 0, 0, 0)
        column.setSpacing(6)
        column.addWidget(self.search)
        column.addWidget(self.list, 1)
        self.fill()

    def fill(self):
        wanted = self.search.text().lower().split()
        self.list.clear()
        for function in self.functions:
            line = function.doc.partition("\n")[0]
            said = f"{function.name} {line}".lower()
            if all(word in said for word in wanted):
                item = QListWidgetItem(Icons.get(function.kind), f"{function.name}({describe_inputs(function)})")
                item.setData(DATA, function.name)
                item.setToolTip(explain(function))
                item.setFont(font(13))
                item.setSizeHint(QSize(0, 26))
                self.list.addItem(item)


class _DraggedList(QListWidget):
    def __init__(self, owner):
        super().__init__(owner)
        self.owner = owner
        self.setDragEnabled(True)
        self.setTextElideMode(Qt.ElideRight)
        self.setIconSize(QSize(16, 16))
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)

    def contextMenuEvent(self, event):
        item = self.itemAt(event.pos())
        if item:
            self.owner.menu_wanted.emit(item.data(DATA), event.globalPos())

    def startDrag(self, actions):
        if self.currentItem():
            drag = QDrag(self)
            drag.setMimeData(make_function_data(self.owner.path, self.currentItem().data(DATA)))
            drag.exec(Qt.CopyAction)
