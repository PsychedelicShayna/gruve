"""The folder of the person as it is on disk, and below it what comes with GRUVE.

A row is a real folder, a real file, or a node in a file. Dragging a row onto a folder moves the file,
and dragging it onto the canvas uses the node that is in it.
"""
from PySide6.QtCore import QFileSystemWatcher, QMimeData, QPoint, QPointF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QIcon, QPainter, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QMenu, QTreeWidget, QTreeWidgetItem

from ...shape.nodes.loading import ENDINGS
from ...shape.nodes.shelf import LIBRARY, PUBLIC
from . import look
from .cards import find_kind

FOLDER, FILE, NODE, GROUP = 'folder', 'file', 'node', 'group'
TITLES = {
    'models.py': 'Models and decisions',
    'rules.py': 'Where wires meet',
    'words.py': 'Words',
    'acts.py': 'Out into the world',
}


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
    opened = Signal(object, str)      # A file, and the node in it or ''.
    looked_at = Signal(object)        # A Known, to explain it.
    make_wanted = Signal(str, object, QPoint)  # What to make, in which folder, and where to ask.
    rename_wanted = Signal(object, QPoint)
    copy_wanted = Signal(object)
    delete_wanted = Signal(object)
    move_wanted = Signal(object, object)

    def __init__(self, shelf, parent=None):
        super().__init__(parent)
        self.shelf, self.now, self.in_use = shelf, (None, ''), ''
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
        self.currentItemChanged.connect(lambda item, _: self._look(item))
        self.watcher = QFileSystemWatcher(self)
        self.soon = QTimer(self, singleShot=True, interval=150)
        self.soon.timeout.connect(self.refresh)
        self.watcher.directoryChanged.connect(lambda _: self.soon.start())
        self.closed = {'gruve:rules.py', 'gruve:words.py', 'gruve:acts.py', 'gruve:models.py',
                       *(f'{path}:' for path in (LIBRARY / 'examples').iterdir())}
        self.itemCollapsed.connect(lambda item: self.closed.add(self._find_key(item)))
        self.itemExpanded.connect(lambda item: self.closed.discard(self._find_key(item)))
        self.refresh()

    # Rows ---------------------------------------------------------------------------------------

    @staticmethod
    def _find_key(item):
        kind, path, name = item.data(0, Qt.UserRole)
        return f'gruve:{path.name}' if kind == GROUP else f'{path}:{name}'

    def _add(self, parent, text, kind, path, name='', glyph='file', tone=look.MUTED, tip=''):
        item = QTreeWidgetItem(parent, [text])
        item.setData(0, Qt.UserRole, (kind, path, name))
        item.setIcon(0, make_icon(glyph, tone))
        item.setToolTip(0, tip)
        return item

    def _add_file(self, parent, path):
        known = self.shelf._known(path) if path.suffix in ENDINGS else {}
        main = find_main(self.shelf, path) if known else ''
        mark = ' •' if path in self.shelf.drafts else ''
        is_code = path.suffix in ENDINGS
        kind = find_kind(known[main]) if known else ''
        glyph = {'circuit': 'circuit', 'node': 'function', 'act': 'act'}.get(kind, 'file' if is_code else 'text')
        tone = look.SKY if kind == 'circuit' else look.MINT if kind == 'act' else look.MUTED
        tip = (
            known[main].face.headline
            if known
            else 'No nodes in it yet' if is_code else 'Text, for example the rules for a model'
        )
        item = self._add(parent, path.name + mark, FILE, path, '', glyph, tone, tip)
        if self.in_use and path == self.shelf.home / self.in_use:
            item.setForeground(0, look.color(look.MINT))
            item.setToolTip(0, f'{tip}\nIn use')
        if len(known) > 1:
            for name, node in known.items():
                self._add_node(item, node)
        return item

    def _add_node(self, parent, known):
        kind = find_kind(known)
        tone = (
            look.SKY
            if kind == 'circuit'
            else look.MINT if kind == 'act' else look.GOLD if known.face.is_rule else look.MUTED
        )
        glyph = 'function' if kind == 'node' and not known.is_library else 'class' if known.kind == 'class' else kind
        return self._add(parent, known.face.name, NODE, known.path, known.face.name, glyph, tone, known.face.headline)

    def _add_folder(self, parent, folder):
        for place in sorted(folder.iterdir(), key=lambda place: (place.is_file(), place.name.lower())):
            if place.name.startswith(('.', '__')):
                continue
            if place.is_dir():
                self._add_folder(self._add(parent, place.name, FOLDER, place, '', 'folder'), place)
            else:
                self._add_file(parent, place)

    def refresh(self):
        shelf = self.shelf
        if not shelf.home.is_dir():
            return  # Someone moved the whole folder away. What was there stays on screen.
        bar = self.verticalScrollBar().value()
        self.blockSignals(True)
        self.clear()
        mine = self._add(self, shelf.home.name, FOLDER, shelf.home, '', 'folder', look.INK, str(shelf.home))
        self._add_folder(mine, shelf.home)
        library = self._add(
            self, 'GRUVE', GROUP, LIBRARY, '', 'library', look.INK, 'Comes with GRUVE. It cannot be changed or deleted'
        )
        examples = self._add(library, 'Examples', GROUP, LIBRARY / 'examples', '', 'folder')
        for path in sorted((LIBRARY / 'examples').iterdir()):
            if path.is_file():
                self._add_file(examples, path)
        for file in PUBLIC:
            if file in TITLES:
                group = self._add(library, TITLES[file], GROUP, LIBRARY / file, '', 'folder')
                for name in shelf.offered:
                    if name in shelf.library and shelf.library[name].path.name == file:
                        self._add_node(group, shelf.library[name])
        for item in self._walk():
            item.setExpanded(self._find_key(item) not in self.closed)
        self.blockSignals(False)
        for path in self.watcher.directories():
            self.watcher.removePath(path)
        self.watcher.addPaths([str(shelf.home), *(str(item.data(0, Qt.UserRole)[1]) for item in self._walk()
                                                  if item.data(0, Qt.UserRole)[0] == FOLDER and item is not mine)])
        self.verticalScrollBar().setValue(bar)
        self.mark(*self.now)

    def _walk(self, parent=None):
        parent = parent or self.invisibleRootItem()
        for row in range(parent.childCount()):
            yield parent.child(row)
            yield from self._walk(parent.child(row))

    def mark(self, path, name=''):
        """Show which file is open."""
        self.now = path, name
        found = None
        for item in self._walk():
            kind, place, own = item.data(0, Qt.UserRole)
            if place == path and (kind == FILE and not found or kind == NODE and own == name and name):
                found = item
        self.blockSignals(True)
        self.setCurrentItem(found)
        self.blockSignals(False)

    def find_known(self, item):
        kind, path, name = item.data(0, Qt.UserRole)
        if path.name in PUBLIC and path.parent == LIBRARY:
            return self.shelf.library.get(name)
        if kind == NODE or kind == FILE and path.suffix in ENDINGS:
            return self.shelf._known(path).get(name or find_main(self.shelf, path))
        return None

    # Hands --------------------------------------------------------------------------------------

    def _look(self, item):
        if item and (known := self.find_known(item)):
            self.looked_at.emit(known)

    def _click(self, item):
        kind, path, name = item.data(0, Qt.UserRole)
        if kind == FILE or kind == NODE and not (path.parent == LIBRARY):
            self.opened.emit(path, name)
        elif kind == NODE:
            self._look(item)
        elif item.parent() or kind == GROUP:
            item.setExpanded(not item.isExpanded())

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

    def _activate(self, item):
        kind, path, name = item.data(0, Qt.UserRole)
        if kind in (FILE, NODE):
            self.opened.emit(path, name)
        else:
            item.setExpanded(not item.isExpanded())

    def find_folder(self, item=None):
        """The folder of a row, for something new to go into."""
        item = item or self.currentItem()
        path = item.data(0, Qt.UserRole)[1] if item else self.shelf.home
        path = path if path.is_dir() else path.parent
        return path if path.is_relative_to(self.shelf.home) else self.shelf.home

    def fill_new(self, menu, folder, place):
        for text, kind in (
            ('Post-processor, made of nodes', 'nodes'),
            ('Python script', '.py'),
            ('Coconut script', '.coco'),
            ('Hy script', '.hy'),
            ('Text, such as rules for a model', '.md'),
            ('Folder', 'folder'),
        ):
            menu.addAction(text, lambda kind=kind: self.make_wanted.emit(kind, folder, place))

    def _open_menu(self, point):
        item = self.itemAt(point)
        place = self.viewport().mapToGlobal(point)
        kind, path, name = item.data(0, Qt.UserRole) if item else (FOLDER, self.shelf.home, '')
        is_mine = path.is_relative_to(self.shelf.home)
        menu = QMenu(self)
        if is_mine:
            self.fill_new(menu.addMenu('New'), self.find_folder(item), place)
            if path != self.shelf.home and kind != NODE:
                menu.addAction('Rename…\tF2', lambda: self.rename_wanted.emit(path, place))
                menu.addSeparator()
                menu.addAction('Move to the trash\tDel', lambda: self.delete_wanted.emit(path))
        elif kind == FILE:
            menu.addAction('Copy to my folder', lambda: self.copy_wanted.emit(path))
        if menu.actions():
            menu.popup(place)

    def keyPressEvent(self, event):
        item = self.currentItem()
        kind, path, _ = item.data(0, Qt.UserRole) if item else ('', None, '')
        is_mine = path and path.is_relative_to(self.shelf.home) and path != self.shelf.home and kind != NODE
        if event.key() == Qt.Key_F2 and is_mine:
            self.rename_wanted.emit(path, self.viewport().mapToGlobal(self.visualItemRect(item).bottomLeft()))
        elif event.key() == Qt.Key_Delete and is_mine:
            self.delete_wanted.emit(path)
        else:
            super().keyPressEvent(event)

    def mimeData(self, items):
        mime = QMimeData()
        kind, path, _ = items[0].data(0, Qt.UserRole)
        known = self.find_known(items[0])
        if known and known.kind == 'node':
            mime.setData('application/x-gruve-node', f'{known.module}:{known.face.name}'.encode())
        if kind == FILE and path.suffix not in ENDINGS:
            place = path.relative_to(self.shelf.home) if path.is_relative_to(self.shelf.home) else (
                f'gruve/{path.relative_to(LIBRARY)}')
            mime.setData('application/x-gruve-text', str(place).encode())
        if kind in (FILE, FOLDER) and path.is_relative_to(self.shelf.home) and path != self.shelf.home:
            mime.setData('application/x-gruve-file', str(path).encode())
        return mime

    def mimeTypes(self):
        return ['application/x-gruve-file']

    def supportedDropActions(self):
        return Qt.MoveAction | Qt.CopyAction

    def dragMoveEvent(self, event):
        super().dragMoveEvent(event)
        item = self.itemAt(event.position().toPoint())
        path = item.data(0, Qt.UserRole)[1] if item else self.shelf.home
        if event.mimeData().hasFormat('application/x-gruve-file') and path.is_relative_to(self.shelf.home):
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
