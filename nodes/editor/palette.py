"""The quick add: type a name or an expression where the new node should be."""
from PySide6.QtCore import QEvent, QPoint, Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QApplication, QFrame, QHeaderView, QLineEdit, QTreeWidget, QTreeWidgetItem

from .choices import search
from .look import FAINT, INK, MUTED, box, font, make_label, mono, name
from .tree import Icons

WIDTH, ROW, MOST = 430, 27, 11


class QuickAdd(QFrame):
    picked = Signal(object, object)  # A Choice, and the Spot that it is for.
    closed = Signal()

    def __init__(self, host):
        super().__init__(host)
        self.setProperty("look", "popup")
        self.setFixedWidth(WIDTH)
        self.head = make_label("", 12, MUTED, called="Quick add note")
        self.field = name(QLineEdit(), "Quick add")
        self.field.setPlaceholderText("Name a function, or write an expression")
        self.field.setFont(font(14))
        self.field.textChanged.connect(self.fill)
        self.field.installEventFilter(self)
        self.list = name(QTreeWidget(), "Quick add list")
        self.list.setColumnCount(2)
        self.list.setHeaderHidden(True)
        self.list.setRootIsDecorated(False)
        self.list.setIndentation(0)
        self.list.setUniformRowHeights(True)
        self.list.setFocusPolicy(Qt.NoFocus)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.list.header().setStretchLastSection(False)
        self.list.header().setSectionResizeMode(0, QHeaderView.Stretch)
        self.list.header().setSectionResizeMode(1, QHeaderView.ResizeToContents)
        self.list.itemClicked.connect(lambda item, _: self.pick(item))
        column = box(self, vertical=True, gap=6, margin=10)
        column.addWidget(self.head)
        column.addWidget(self.field)
        column.addWidget(self.list)
        self.spot, self.choices, self.module, self.graph, self.wire = None, [], None, None, ""
        self.home = None  # What had the focus before.
        self.hide()

    def open(self, spot, at, choices, module, graph, wire, note):
        """Ask for a node for this Spot, next to a place of the screen."""
        self.home = QApplication.focusWidget()
        self.spot, self.choices, self.module, self.graph, self.wire = spot, choices, module, graph, wire
        self.head.setText(note)
        self.field.clear()
        self.fill()
        self.setFixedHeight(self.sizeHint().height())
        room, place = self.parentWidget().rect(), self.parentWidget().mapFromGlobal(at) + QPoint(-30, 12)
        lowest = room.height() - 90 - MOST * ROW  # The list can still grow when somebody types.
        self.move(max(min(place.x(), room.width() - WIDTH - 10), 10), max(min(place.y(), lowest), 10))
        self.show()
        self.raise_()
        self.field.setFocus()
        QApplication.instance().installEventFilter(self)

    def close_up(self):
        if self.isVisible():
            QApplication.instance().removeEventFilter(self)
            has_focus = self.field.hasFocus()
            self.hide()
            self.closed.emit()
            if has_focus and self.home:
                self.home.setFocus()

    def fill(self):
        self.list.clear()
        for choice in search(self.choices, self.field.text(), self.module, self.graph, self.wire):
            item = QTreeWidgetItem(self.list, [choice.title, choice.note])
            item.setData(0, Qt.UserRole, choice)
            is_code = choice.kind in ("expression", "python")
            item.setFont(0, mono(12) if is_code else font(13))
            item.setFont(1, font(12))
            item.setForeground(0, QColor(INK))
            item.setForeground(1, QColor(FAINT))
            item.setIcon(0, Icons.get({"python": "function", "expression": "class", "new": "function",
                                       "prompt": "text"}.get(choice.kind, choice.kind)))
            for column in (0, 1):
                item.setToolTip(column, choice.tip)
        if self.list.topLevelItemCount():
            self.list.setCurrentItem(self.list.topLevelItem(0))
        self.list.setFixedHeight(min(max(self.list.topLevelItemCount(), 1), MOST) * ROW + 4)
        self.setFixedHeight(self.sizeHint().height())

    def pick(self, item=None):
        item = item or self.list.currentItem()
        if item:
            choice, spot = item.data(0, Qt.UserRole), self.spot
            self.close_up()
            self.picked.emit(choice, spot)

    def eventFilter(self, watched, event):
        if event.type() == QEvent.MouseButtonPress and watched is not self.field and self.isVisible():
            if not self.rect().contains(self.mapFromGlobal(event.globalPosition().toPoint())):
                self.close_up()  # The click still does what it does without us.
        elif event.type() == QEvent.KeyPress and watched is self.field:
            return self._press(event)
        return False

    def _press(self, event):
        steps = {Qt.Key_Down: 1, Qt.Key_Up: -1, Qt.Key_PageDown: MOST, Qt.Key_PageUp: -MOST, Qt.Key_Tab: 1,
                 Qt.Key_Backtab: -1}
        if event.key() == Qt.Key_Escape:
            self.close_up()
        elif event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.pick()
        elif event.key() in steps:
            count = self.list.topLevelItemCount()
            if count:
                row = self.list.indexOfTopLevelItem(self.list.currentItem()) + steps[event.key()]
                self.list.setCurrentItem(self.list.topLevelItem(min(max(row, 0), count - 1)))
        else:
            return False
        return True
