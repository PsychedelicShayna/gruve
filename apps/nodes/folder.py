"""The folder of the person as it is on disk, and below it the files that come with GRUVE.

A row is a real folder or a real file, and nothing else. What is in a file is seen by opening it.
Dragging a row onto a folder moves the file, and dragging it onto the canvas uses the node that is in it.
"""
from PySide6.QtCore import QFileSystemWatcher, QMimeData, QPoint, QPointF, QRectF, Qt, QTimer, QUrl, Signal
from PySide6.QtGui import QDesktopServices, QIcon, QPainter, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QApplication, QMenu, QTreeWidget, QTreeWidgetItem

from ...shape.nodes.shelf import LIBRARY, PUBLIC
from . import look
from .cards import find_kind

NEW = ('New graph…', 'graph'), ('New Python file…', '.py'), ('New text…', '.md'), ('New folder…', 'folder')


def find_main(shelf, path):
    """The node that a file is about: the one with its name, or else the last one."""
    faces = shelf.faces(path)
    return path.stem if path.stem in faces else next(reversed(faces), '')


def make_icon(kind, name=look.MUTED, known={}):
    if (kind, name) not in known:
        picture = QPixmap(32, 32)
        picture.fill(Qt.transparent)
        painter = QPainter(picture)
        painter.setRenderHint(QPainter.Antialiasing)
        look.draw_glyph(painter, kind, QRectF(2, 2, 28, 28), name)
        painter.end()
        known[kind, name] = QIcon(picture)
    return known[kind, name]


class Folder(QTreeWidget):
    opened = Signal(object)
    make_wanted = Signal(str, object, QPoint)  # What to make, in which folder, and where to ask.
    rename_wanted = Signal(object, QPoint)
    copy_wanted = Signal(object)
    delete_wanted = Signal(object)
    move_wanted = Signal(object, object)
    use_wanted = Signal(object)

    def __init__(self, shelf, parent=None):
        super().__init__(parent)
        self.shelf, self.now, self.used = shelf, None, None
        self.setHeaderHidden(True)
        self.setIndentation(16)
        self.setAccessibleName('Files')
        self.setDragDropMode(QAbstractItemView.DragDrop)
        self.setDefaultDropAction(Qt.MoveAction)
        self.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.setExpandsOnDoubleClick(False)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.customContextMenuRequested.connect(self._open_menu)
        self.itemClicked.connect(self._click)
        self.itemActivated.connect(self._activate)
        self.watcher = QFileSystemWatcher(self)
        self.soon = QTimer(self, singleShot=True, interval=150)
        self.soon.timeout.connect(self.refresh)
        self.watcher.directoryChanged.connect(lambda _: self.soon.start())
        self.closed = {LIBRARY}
        self.itemCollapsed.connect(lambda item: self.closed.add(self.find_path(item)))
        self.itemExpanded.connect(lambda item: self.closed.discard(self.find_path(item)))
        self.refresh()

    # Rows ---------------------------------------------------------------------------------------

    @staticmethod
    def find_path(item):
        return item.data(0, Qt.UserRole)

    def _add(self, parent, text, path, glyph, tone=look.MUTED, tip=''):
        item = QTreeWidgetItem(parent, [text])
        item.setData(0, Qt.UserRole, path)
        item.setIcon(0, make_icon(glyph, tone))
        item.setToolTip(0, tip)
        return item

    def _add_file(self, parent, path):
        known = self.shelf._known(path).get(find_main(self.shelf, path)) if path.suffix == '.py' else None
        kind = find_kind(known) if known else ''
        glyph = 'circuit' if kind == 'circuit' else 'function' if path.suffix == '.py' else 'text'
        tip = known.face.headline if known else ''
        if self.used == path:
            tip = f'In use while you dictate. {tip}'
        mark = ' •' * (path in self.shelf.drafts) + ' (in use)' * (self.used == path)
        self._add(parent, path.name + mark, path, glyph, look.SKY if kind == 'circuit' else look.MUTED, tip)

    def _add_folder(self, parent, folder):
        for place in sorted(folder.iterdir(), key=lambda place: (place.is_file(), place.name.lower())):
            if place.name.startswith(('.', '__')):
                continue
            if place.is_dir():
                self._add_folder(self._add(parent, place.name, place, 'folder'), place)
            else:
                self._add_file(parent, place)

    def refresh(self):
        shelf = self.shelf
        if not shelf.home.is_dir():
            return  # Someone moved the whole folder away. What was there stays on screen.
        bar = self.verticalScrollBar().value()
        self.blockSignals(True)
        self.clear()
        self._add_folder(self, shelf.home)
        library = self._add(self, 'gruve', LIBRARY, 'library', look.INK,
                            'Comes with GRUVE, to read. `from gruve import *` brings it in')
        self._add_folder(self._add(library, 'examples', LIBRARY / 'examples', 'folder'), LIBRARY / 'examples')
        for file in PUBLIC:
            self._add(library, file, LIBRARY / file, 'function')
        for item in self._walk():
            item.setExpanded(self.find_path(item) not in self.closed)
        self.blockSignals(False)
        for path in self.watcher.directories():
            self.watcher.removePath(path)
        self.watcher.addPaths([str(shelf.home), *(str(path) for item in self._walk() if self._is_mine(
            path := self.find_path(item)) and path.is_dir())])
        self.verticalScrollBar().setValue(bar)
        self.mark(self.now)

    def _walk(self, parent=None):
        parent = parent or self.invisibleRootItem()
        for row in range(parent.childCount()):
            yield parent.child(row)
            yield from self._walk(parent.child(row))

    def mark(self, path):
        """Show which file is open."""
        self.now = path
        self.blockSignals(True)
        self.setCurrentItem(next((item for item in self._walk() if self.find_path(item) == path), None))
        self.blockSignals(False)

    def _is_mine(self, path):
        return path is not None and path.is_relative_to(self.shelf.home)

    # Hands --------------------------------------------------------------------------------------

    def _activate(self, item):
        path = self.find_path(item)
        item.setExpanded(not item.isExpanded()) if path.is_dir() else self.opened.emit(path)

    def _click(self, item):
        """Look at it, and keep the keyboard here for F2 and Del. Enter and a double click go there."""
        self._activate(item)
        self.setFocus()

    def drawBranches(self, painter, rect, index):
        """A small arrow for what can be opened. The style sheet hides that of the system."""
        if self.model().hasChildren(index):
            painter.save()
            painter.setRenderHint(QPainter.Antialiasing)
            painter.setPen(look.pen(look.FAINT, 1.5))
            x, y = rect.right() - 8, rect.center().y() + 1
            if self.isExpanded(index):
                painter.drawPolyline([QPointF(x - 3.5, y - 2), QPointF(x, y + 2), QPointF(x + 3.5, y - 2)])
            else:
                painter.drawPolyline([QPointF(x - 1.5, y - 3.5), QPointF(x + 2, y), QPointF(x - 1.5, y + 3.5)])
            painter.restore()

    def find_folder(self, item=None):
        """The folder of a row, for something new to go into."""
        path = self.find_path(item) if item else self.shelf.home
        path = path if path.is_dir() else path.parent
        return path if self._is_mine(path) else self.shelf.home

    def fill_new(self, menu, folder, place):
        for text, kind in NEW:
            menu.addAction(text, lambda kind=kind: self.make_wanted.emit(kind, folder, place))

    def _open_menu(self, point):
        item, place = self.itemAt(point), self.viewport().mapToGlobal(point)
        self.make_menu(item, place).popup(place)

    def make_menu(self, item, place):
        path = self.find_path(item) if item else self.shelf.home
        menu = QMenu(self)
        if not self._is_mine(path):
            if path.parent.name == 'examples':
                menu.addAction('Copy to my folder', lambda: self.copy_wanted.emit(path))
        else:
            if self.shelf.faces(path) if path.suffix == '.py' else False:
                menu.addAction('Use it while I dictate…', lambda: self.use_wanted.emit(path))
                menu.addSeparator()
            self.fill_new(menu, self.find_folder(item), place)
            menu.addSeparator()
            if path != self.shelf.home:
                menu.addAction('Rename…\tF2', lambda: self.rename_wanted.emit(path, place))
                if path.is_file():
                    menu.addAction('Duplicate', lambda: self.copy_wanted.emit(path))
                menu.addAction('Move to the trash\tDel', lambda: self.delete_wanted.emit(path))
                menu.addSeparator()
        menu.addAction('Copy its path', lambda: QApplication.clipboard().setText(str(path)))
        folder = path if path.is_dir() else path.parent
        menu.addAction('Show it in the file manager', lambda: QDesktopServices.openUrl(QUrl.fromLocalFile(str(folder))))
        return menu

    def keyPressEvent(self, event):
        item = self.currentItem()
        path = self.find_path(item) if item else None
        if event.key() == Qt.Key_F2 and self._is_mine(path):
            self.rename_wanted.emit(path, self.viewport().mapToGlobal(self.visualItemRect(item).bottomLeft()))
        elif event.key() == Qt.Key_Delete and self._is_mine(path):
            self.delete_wanted.emit(path)
        else:
            super().keyPressEvent(event)

    def mimeData(self, items):
        mime, path = QMimeData(), self.find_path(items[0])
        if path.suffix == '.py' and (self._is_mine(path)):
            if known := self.shelf._known(path).get(find_main(self.shelf, path)):
                mime.setData('application/x-gruve-node', f'{known.module}:{known.face.name}'.encode())
        elif path.is_file() and path.suffix != '.py':
            place = path.relative_to(self.shelf.home) if self._is_mine(path) else f'gruve/{path.relative_to(LIBRARY)}'
            mime.setData('application/x-gruve-text', str(place).encode())
        if self._is_mine(path):
            mime.setData('application/x-gruve-file', str(path).encode())
        return mime

    def mimeTypes(self):
        return ['application/x-gruve-file']

    def supportedDropActions(self):
        return Qt.MoveAction | Qt.CopyAction

    def dragMoveEvent(self, event):
        super().dragMoveEvent(event)
        item = self.itemAt(event.position().toPoint())
        if event.mimeData().hasFormat('application/x-gruve-file') and (not item or self._is_mine(self.find_path(item))):
            event.acceptProposedAction()
        else:
            event.ignore()

    def dropEvent(self, event):
        if event.mimeData().hasFormat('application/x-gruve-file'):
            path = self.shelf.home / bytes(event.mimeData().data('application/x-gruve-file')).decode()
            folder = self.find_folder(self.itemAt(event.position().toPoint()))
            event.setDropAction(Qt.CopyAction)  # The rows follow the disk. Qt must not remove any by itself.
            event.accept()
            if folder != path.parent:
                self.move_wanted.emit(path, folder / path.name)
