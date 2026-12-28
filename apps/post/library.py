"""Every name a graph can use, with what it does: the prelude, and the nodes in the folders in reach.

Choosing a name shows its documentation here and its definition in the editor. Double-click places
it on the canvas.
"""
import html
import inspect

from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import (QHBoxLayout, QLabel, QLineEdit, QPushButton, QSizePolicy, QTreeWidget, QTreeWidgetItem,
                               QVBoxLayout, QWidget)

from ...shape.post import prelude
from ...shape.post.wiring import Node
from . import theme


def describe(name, value):
    """(how it is written, what kind of thing it is, its documentation) for one name."""
    if isinstance(value, Node):
        about = theme.KINDS.get(value.kind, ('', ''))[1]
        return value.signature, f'{value.shape}  ·  {about}', value.__doc__ or ''
    try:
        written = f'{name}{inspect.signature(value)}'
    except (TypeError, ValueError):
        written = name
    kind = 'a class of the library' if isinstance(value, type) else 'a function' if callable(value) else 'a value'
    return written, kind, inspect.getdoc(value) or ''


class Library(QWidget):
    definition_wanted = Signal(str, object)   # Show where this name is written: the name and what it is.
    place_wanted = Signal(str)                # Put this node on the canvas.

    def __init__(self):
        super().__init__()
        self.names = {}
        self.find = QLineEdit()
        self.find.setPlaceholderText('Find a name')
        self.find.setFont(theme.font(13))
        self.find.textChanged.connect(self._fill)
        self.tree = QTreeWidget()
        self.tree.setHeaderHidden(True)
        self.tree.setIndentation(12)
        self.tree.setFont(theme.mono(12))
        self.tree.currentItemChanged.connect(self._chosen)
        self.tree.itemDoubleClicked.connect(self._place)
        self.card = QLabel()
        self.card.setObjectName('card')
        self.card.setWordWrap(True)
        self.card.setTextFormat(Qt.RichText)
        self.card.setFont(theme.font(12))
        self.card.setAlignment(Qt.AlignTop | Qt.AlignLeft)
        self.card.setMinimumHeight(96)
        self.card.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)   # Long text wraps or is cut, the side stays.
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.setSpacing(6)
        layout.addWidget(self.find)
        layout.addWidget(self.tree, 1)
        layout.addWidget(self.card)
        self.place = QPushButton('Place on the canvas')
        self.place.setObjectName('quiet')
        self.place.clicked.connect(lambda: self._place(self.tree.currentItem()))
        self.where = QPushButton('Definition')
        self.where.setObjectName('quiet')
        self.where.clicked.connect(self._definition)
        buttons = QHBoxLayout()
        buttons.setSpacing(2)
        buttons.addWidget(self.place)
        buttons.addWidget(self.where)
        buttons.addStretch(1)
        layout.addLayout(buttons)
        self.show_names({})

    def show_names(self, names):
        """List the names a file starts with. Without any, only the prelude."""
        names = {name: value for name, value in names.items() if not name.startswith('_')} or {
            name: getattr(prelude, name) for name in prelude.__all__}
        same = set(names) == set(self.names)
        self.names = names
        if not same:
            self._fill()

    def _fill(self, *_):
        wanted = self.find.text().strip().lower()
        self.tree.clear()
        grouped = {name for _, _, names in prelude.GROUPS for name in names}
        near = sorted(name for name, value in self.names.items()
                      if name not in grouped and isinstance(value, Node) and getattr(prelude, name, None) is not value)
        groups = ([('In reach', 'Nodes and graphs in this folder and the folders above it.', near)] if near else [])
        groups += [(title, about, names) for title, about, names in prelude.GROUPS]
        for title, about, names in groups:
            shown = [name for name in names if name in self.names and wanted in name.lower()]
            if not shown:
                continue
            head = QTreeWidgetItem(self.tree, [title.upper()])
            head.setFlags(Qt.ItemIsEnabled)
            head.setFont(0, theme.font(11, 600))
            head.setForeground(0, QColor(theme.FAINT))
            head.setToolTip(0, about)
            for name in shown:
                value = self.names[name]
                row = QTreeWidgetItem(head, [name])
                row.setData(0, Qt.UserRole, name)
                shade = theme.KINDS.get(value.kind, (theme.INK,))[0] if isinstance(value, Node) else theme.MUTED
                row.setForeground(0, QColor(shade))
                row.setToolTip(0, describe(name, value)[0])
            head.setExpanded(True)
        if not self.tree.currentItem():
            self.card.setText(f'<span style="color:{theme.MUTED}">Choose a name to read what it does. '
                              'Double-click to place it on the canvas.</span>')
        self._buttons()

    def _buttons(self):
        item = self.tree.currentItem()
        name = item.data(0, Qt.UserRole) if item else None
        self.place.setEnabled(bool(name) and isinstance(self.names.get(name), Node))
        self.where.setEnabled(bool(name) and callable(self.names.get(name)))

    def _definition(self):
        item = self.tree.currentItem()
        name = item.data(0, Qt.UserRole) if item else None
        if name in self.names:
            self.definition_wanted.emit(name, self.names[name])

    def _chosen(self, item, _=None):
        name = item.data(0, Qt.UserRole) if item else None
        if not name or name not in self.names:
            return self._buttons()
        value = self.names[name]
        written, kind, doc = describe(name, value)
        first, _, rest = doc.partition('\n\n')
        self.card.setText(
            f'<div style="font-family:monospace;color:{theme.INK}"><b>{html.escape(written)}</b></div>'
            f'<div style="color:{theme.FAINT};margin-top:3px">{html.escape(kind)}</div>'
            f'<div style="margin-top:6px">{html.escape(" ".join(first.split()))}</div>'
            + (f'<div style="color:{theme.MUTED};margin-top:6px;font-family:monospace;white-space:pre-wrap">'
               f'{html.escape(inspect.cleandoc(rest))}</div>' if rest.strip() else ''))
        self._buttons()

    def _place(self, item, _=None):
        name = item.data(0, Qt.UserRole) if item else None
        if name and isinstance(self.names.get(name), Node):
            self.place_wanted.emit(name)

    def choose(self, name):
        for index in range(self.tree.topLevelItemCount()):
            head = self.tree.topLevelItem(index)
            for row in range(head.childCount()):
                if head.child(row).data(0, Qt.UserRole) == name:
                    self.tree.setCurrentItem(head.child(row))
                    return True
        return False
