"""The list that opens where a node is to be added: every name in reach, found by typing.

What is typed does not have to be one of the names. Anything that is a node in Python can be
placed, such as `replace("teh", "the")` or `lambda envelope: envelope`. A name that nothing has yet
becomes a new function in the file, for the user to write.
"""
from PySide6.QtCore import QEvent, Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QFrame, QLabel, QLineEdit, QListWidget, QListWidgetItem, QVBoxLayout

from ...shape.post import prelude
from ...shape.post.wiring import Node
from . import theme

_ORDER = [name for _, _, names in prelude.GROUPS for name in names]
WRITE = '\0write'   # The row that makes a new function.


def placeable(names):
    """The nodes among the names, the ones of the folders first, then the prelude in its own order."""
    nodes = {name: value for name, value in names.items() if isinstance(value, Node) and not name.startswith('_')}
    near = sorted(name for name, value in nodes.items() if getattr(prelude, name, None) is not value)
    library = [name for name in _ORDER if name in nodes and name not in near]
    return [(name, nodes[name]) for name in near + library]


class Palette(QFrame):
    chosen = Signal(str)        # A node as it is to be written.
    write_wanted = Signal(str)  # The name of a function to write, or '' to be asked for one.

    def __init__(self, names, parent=None, title='Add a node'):
        super().__init__(parent, Qt.Popup)
        self.setObjectName('palette')
        self.setStyleSheet(f'QFrame#palette {{ background:{theme.RAISED}; border:1px solid #4b5b70; border-radius:10px; }}')
        self.nodes = placeable(names)
        self.find = QLineEdit()
        self.find.setFont(theme.mono(13))
        self.find.setPlaceholderText('A node, or any Python that is one')
        self.find.textChanged.connect(self._fill)
        self.find.installEventFilter(self)
        self.list = QListWidget()
        self.list.setFont(theme.mono(12))
        self.list.setFixedSize(440, 300)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.list.itemClicked.connect(lambda item: self._choose(item.data(Qt.UserRole)))
        title = QLabel(title)
        title.setObjectName('muted')
        title.setFont(theme.font(12))
        layout = QVBoxLayout(self)
        layout.setContentsMargins(10, 9, 10, 10)
        layout.setSpacing(7)
        layout.addWidget(title)
        layout.addWidget(self.find)
        layout.addWidget(self.list)
        self._fill()
        self.find.setFocus()

    def _fill(self, *_):
        typed = self.find.text().strip().lower()
        self.list.clear()
        starts = [(name, node) for name, node in self.nodes if name.lower().startswith(typed)]
        holds = [(name, node) for name, node in self.nodes if typed in name.lower() and (name, node) not in starts]
        for name, node in starts + holds:
            first = ' '.join((node.__doc__ or '').split('\n\n')[0].split())
            item = QListWidgetItem(f'{name:<18} {first[:41]}{"…" if len(first) > 41 else ""}')
            item.setData(Qt.UserRole, name)
            item.setForeground(QColor(theme.KINDS.get(node.kind, theme.KINDS['python'])[0]))
            item.setToolTip(f'{node.signature}\n\n{node.__doc__ or ""}')
            self.list.addItem(item)
        new = self.find.text().strip()
        if not new or (new.isidentifier() and not any(name == new for name, _ in self.nodes)):
            item = QListWidgetItem(f'+ New Python node {new}'.rstrip() + '    a function of your own, written in this file')
            item.setData(Qt.UserRole, WRITE)
            item.setForeground(QColor(theme.INK))
            self.list.addItem(item)
        if self.list.count():
            self.list.setCurrentRow(0)

    def eventFilter(self, watched, event):
        if watched is self.find and event.type() == QEvent.KeyPress:
            if event.key() in (Qt.Key_Down, Qt.Key_Up):
                step = 1 if event.key() == Qt.Key_Down else -1
                self.list.setCurrentRow(max(0, min(self.list.count() - 1, self.list.currentRow() + step)))
                return True
            if event.key() in (Qt.Key_Return, Qt.Key_Enter):
                self.accept_typed()
                return True
        return super().eventFilter(watched, event)

    def accept_typed(self):
        """Take the chosen name, or what was typed as it is if no name fits it."""
        item = self.list.currentItem()
        typed = self.find.text().strip()
        if item is not None:
            self._choose(item.data(Qt.UserRole))
        elif typed:
            self._choose(typed)

    def _choose(self, text):
        typed = self.find.text().strip()
        self.close()
        if text == WRITE:
            self.write_wanted.emit(typed if typed.isidentifier() else '')
        else:
            self.chosen.emit(text)
