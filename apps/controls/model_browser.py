"""Every model a provider lists, in one window with a search field.

When the names begin with a provider of their own, as NeoProxy's do, those providers come first and
each opens its models. At the top the search covers every model; inside a provider it covers that
provider. Text between two slashes is a regular expression: /opus-5-[56]/. Anything else is looked for
as it is written.
"""
import re

from PySide6.QtCore import QEvent, QPoint, Qt, Signal
from PySide6.QtWidgets import QApplication, QFrame, QLineEdit, QListWidget, QListWidgetItem

from .theme import STYLE, Button, box, font, label, line

BACK = "‹  All providers"
POPUP = STYLE + "QFrame#models { background:#1d2633; border:1px solid #414f61; border-radius:10px; }"


def split(model):
    """The provider part of a model's name, and the rest."""
    parts = model.split("/")
    if parts[0] == "neoproxy" and len(parts) >= 3:
        return parts[1], "/".join(parts[2:])
    return (parts[0], "/".join(parts[1:])) if len(parts) > 1 else ("", model)


def title(group):
    return group.removeprefix("openai-compatible-") or "other"


def matching(query, models):
    """The models a search finds, or None when a regular expression is not one."""
    if len(query) > 1 and query.startswith("/") and query.endswith("/"):
        try:
            pattern = re.compile(query[1:-1], re.IGNORECASE)
        except re.error:
            return None
        return [model for model in models if pattern.search(model)]
    query = query.casefold()
    return [model for model in models if query in model.casefold()]


class Browser(QFrame):
    chosen = Signal(str)

    def __init__(self, parent):
        super().__init__(parent, Qt.Popup)
        self.setObjectName("models")
        self.setStyleSheet(POPUP)
        self.models, self.group, self.problem = [], None, ""
        column = box(self, vertical=True, gap=7, margin=9)
        self.search = QLineEdit()
        self.search.setFont(font(13))
        self.search.setAccessibleName("Search models")
        self.search.installEventFilter(self)
        self.search.textChanged.connect(lambda _: self.show_rows())
        column.addWidget(self.search)
        self.list = QListWidget()
        self.list.setFont(font(12))
        self.list.setAccessibleName("Models")
        self.list.setUniformItemSizes(True)  # There can be thousands.
        self.list.setTextElideMode(Qt.ElideMiddle)
        self.list.setFocusPolicy(Qt.NoFocus)  # Typing keeps going into the search field.
        # A click only marks a model, to read or to insert with the button. A provider opens at once.
        self.list.itemClicked.connect(lambda item: item.data(Qt.UserRole)[0] == "group" and self.pick(item))
        self.list.itemDoubleClicked.connect(lambda item: item.data(Qt.UserRole)[0] == "model" and self.pick(item))
        self.list.currentItemChanged.connect(lambda *_: self.offer())
        column.addWidget(self.list, 1)
        self.note = label("", 11, wrap=True)
        self.insert = Button("Insert Model Slug", self.insert_marked, "primary")
        self.insert.setFont(font(12, 600))
        self.insert.setFixedHeight(30)
        self.insert.setFocusPolicy(Qt.NoFocus)
        self.insert.setEnabled(False)
        column.addLayout(line((self.note, 1), self.insert))
        self.resize(480, 560)

    def open(self, beside):
        """Show the list from its top, under the button that asked for it."""
        self.group = None
        self.search.clear()
        self.show_rows()
        below = beside.mapToGlobal(QPoint(beside.width() - self.width(), beside.height() + 4))
        screen = (QApplication.screenAt(beside.mapToGlobal(QPoint())) or self.screen()).availableGeometry()
        self.move(max(screen.left(), min(below.x(), screen.right() - self.width())),
                  max(screen.top(), min(below.y(), screen.bottom() - self.height())))
        self.show()
        self.search.setFocus()

    def fill(self, models, problem=""):
        """The list, which can arrive while the window is open."""
        if list(models) != self.models or problem != self.problem:
            self.models, self.problem = list(models), problem
            self.show_rows()

    def groups(self):
        counts = {}
        for model in self.models:
            counts[split(model)[0]] = counts.get(split(model)[0], 0) + 1
        return counts

    def show_rows(self):
        query, group, counts = self.search.text().strip(), self.group, self.groups()
        nested = len(counts) > 1
        pool = [m for m in self.models if group is None or split(m)[0] == group]
        inside = title(group) if group is not None else ""
        self.search.setPlaceholderText(f"Search {inside}, or /regex/" if inside else "Search every model, or /regex/")
        rows, note = [], ""

        def name(model):
            if not nested:
                return model
            return split(model)[1] if group is not None else f"{title(split(model)[0])}  /  {split(model)[1]}"

        if query:
            found = matching(query, pool)
            if found is None:
                note = "That is not a regular expression yet."
            else:
                rows, note = [(name(m), ("model", m)) for m in found], f"{len(found)} found"
        elif group is not None or not nested:
            rows, note = [(name(m), ("model", m)) for m in pool], f"{len(pool)} models"
        else:
            rows = [(f"{title(key)}   ({count})  ›", ("group", key)) for key, count in
                    sorted(counts.items(), key=lambda item: title(item[0]))]
            note = f"{len(self.models)} models from {len(counts)} providers"
        if self.problem:
            note = self.problem
        elif not self.models:
            note = "Asking for the list…"
        if group is not None:
            rows.insert(0, (BACK, ("group", None)))
        self.list.clear()
        for text, what in rows:
            item = QListWidgetItem(text)
            item.setData(Qt.UserRole, what)
            if what[0] == "model":
                item.setToolTip(what[1])
            self.list.addItem(item)
        if rows:
            self.list.setCurrentRow(1 if group is not None and len(rows) > 1 else 0)
        self.note.setText(note)
        self.offer()

    def offer(self):
        item = self.list.currentItem()
        self.insert.setEnabled(bool(item) and item.data(Qt.UserRole)[0] == "model")

    def insert_marked(self):
        if self.insert.isEnabled():
            self.pick(self.list.currentItem())

    def pick(self, item):
        kind, value = item.data(Qt.UserRole)
        if kind == "group":
            self.group = value
            self.search.clear()
            self.show_rows()
            self.search.setFocus()
        else:
            self.close()
            self.chosen.emit(value)

    def eventFilter(self, watched, event):
        if event.type() != QEvent.KeyPress:
            return False
        key, row = event.key(), self.list.currentRow()
        if key in (Qt.Key_Down, Qt.Key_Up):
            self.list.setCurrentRow(max(0, min(self.list.count() - 1, row + (1 if key == Qt.Key_Down else -1))))
        elif key in (Qt.Key_Return, Qt.Key_Enter):
            if item := self.list.currentItem():
                self.pick(item)
        elif key == Qt.Key_Backspace and not self.search.text() and self.group is not None:
            self.group = None
            self.show_rows()
        elif key == Qt.Key_Escape:
            self.close()
        else:
            return False
        return True
