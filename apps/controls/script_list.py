"""The files that can be edited, grouped by whom they belong to."""
from PySide6.QtCore import QRect, QSize, Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QLineEdit, QListWidget, QListWidgetItem, QStyledItemDelegate, QVBoxLayout, QWidget

from .script_files import LINKED, OTHER, OWN, USED
from .theme import GOLD, INK, MUTED, SKY, font

FILE, ROLE, EDITED = Qt.UserRole, Qt.UserRole + 1, Qt.UserRole + 2


def name_group(file, pipeline):
    return {OWN: 'In this pipeline', USED: 'Shared, used here', LINKED: f'In {file.owner}, linked here',
            OTHER: 'Other shared scripts'}[file.group]


class Rows(QStyledItemDelegate):
    """The name on the left, and on the right what it is to this pipeline."""

    def sizeHint(self, option, index):
        return QSize(100, 32 if index.data(FILE) else 30)

    def paint(self, painter, option, index):
        file, area = index.data(FILE), option.rect
        painter.save()
        if not file:
            painter.setFont(font(11, 600, 1.2))
            painter.setPen(QColor(MUTED))
            painter.drawText(area.adjusted(6, 0, -6, -4), Qt.AlignLeft | Qt.AlignBottom,
                             painter.fontMetrics().elidedText(index.data(), Qt.ElideRight, area.width() - 12))
            painter.restore()
            return
        if index.data(ROLE):  # The one on screen.
            painter.setPen(QColor(SKY))
            painter.setBrush(QColor('#283447'))
            painter.drawRoundedRect(area.adjusted(1, 1, -2, -2), 7, 7)
        elif self.parent().currentIndex() == index and self.parent().hasFocus():
            painter.setPen(QColor(MUTED))
            painter.drawRoundedRect(area.adjusted(1, 1, -2, -2), 7, 7)
        painter.setFont(font(13))
        role = 'edited' if index.data(EDITED) else file.tell_role()
        width = min(painter.fontMetrics().horizontalAdvance(role) + 3, area.width() // 2)
        painter.setPen(QColor(GOLD if index.data(EDITED) or not file.exists else MUTED))
        painter.drawText(QRect(area.right() - width - 9, area.top(), width, area.height()), Qt.AlignRight | Qt.AlignVCenter,
                         painter.fontMetrics().elidedText(role, Qt.ElideRight, width))
        painter.setFont(font(15))
        painter.setPen(QColor(INK if file.editable else MUTED))
        room = QRect(area.left() + 10, area.top(), area.width() - width - 28, area.height())
        painter.drawText(room, Qt.AlignLeft | Qt.AlignVCenter,
                         painter.fontMetrics().elidedText(index.data(), Qt.ElideMiddle, room.width()))
        painter.restore()


class FileList(QWidget):
    chosen = Signal(object)

    def __init__(self):
        super().__init__()
        self.listed = (), '', None, set()  # The files, the pipeline, which one is on screen, and the edited ones.
        self.search = QLineEdit()
        self.search.setPlaceholderText('Find a file…')
        self.search.setAccessibleName('Find a script or prompt')
        self.search.setClearButtonEnabled(True)
        self.rows = QListWidget()
        self.rows.setAccessibleName('Scripts and prompts')
        self.rows.setItemDelegate(Rows(self.rows))
        self.rows.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.rows.setStyleSheet('QListWidget { padding: 4px; }')
        column = QVBoxLayout(self)
        column.setContentsMargins(0, 0, 0, 0)
        column.addWidget(self.search)
        column.addWidget(self.rows, 1)
        self.search.textChanged.connect(self._fill)
        self.search.returnPressed.connect(self._open_first)
        self.rows.itemActivated.connect(self._choose)
        self.rows.itemClicked.connect(self._choose)

    def _choose(self, item):
        if file := item.data(FILE):
            self.chosen.emit(file)

    def _open_first(self):
        first = next((item for row in range(self.rows.count()) if (item := self.rows.item(row)).data(FILE)), None)
        if first:
            self._choose(first)

    def _fill(self, *_):
        words, group, current = self.search.text().casefold().split(), None, None
        files, pipeline, shown, edited = self.listed
        self.rows.clear()
        for file in files:
            if not all(word in f'{file.name} {file.owner} {file.kind}'.casefold() for word in words):
                continue
            title = name_group(file, pipeline)
            if title != group:
                group = title
                heading = QListWidgetItem(title.upper(), self.rows)
                heading.setFlags(Qt.NoItemFlags)
            item = QListWidgetItem(file.name or 'New script', self.rows)
            item.setData(FILE, file)
            item.setData(ROLE, file.key == shown)
            item.setData(EDITED, file.key in edited)
            item.setToolTip(f'{file.path}\n{file.tell_owner()}. {file.tell_reach()}')
            item.setData(Qt.AccessibleTextRole, ', '.join(filter(None, (
                item.text(), file.tell_role(), title, 'edited' if file.key in edited else ''))))
            if file.key == shown:
                current = item
        if current:
            self.rows.setCurrentItem(current)

    def show_files(self, files, pipeline, shown, edited):
        """Show these files. The rows are only made again when something about them is different."""
        listed = files, pipeline, shown, edited
        if listed != self.listed:
            self.listed = listed
            self._fill()
