"""The folders of the post-processors, shown as they are on disk.

Nothing is invented here: a row is a file or a folder, and moving a row moves the file. Dragging a
node file one folder up is how it becomes shared. The only marks are the kind of a file, taken
from what it contains, and which post-processor dictation uses.
"""
from pathlib import Path

from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QColor, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QInputDialog, QMenu, QTreeWidget, QTreeWidgetItem

from ...shape.post.folders import GRAPH_FILE, NEW_GRAPH, NEW_NODE
from . import theme

PATH = Qt.UserRole


def icon(kind, in_use=False):
    """A small drawing for a kind of row: folder, graph, python, text or other."""
    picture = QPixmap(36, 36)
    picture.setDevicePixelRatio(2)
    picture.fill(Qt.transparent)
    painter = QPainter(picture)
    painter.setRenderHint(QPainter.Antialiasing)
    if kind == 'folder':
        painter.setPen(QPen(QColor(theme.MUTED), 1.3))
        painter.setBrush(QColor('#243042'))
        painter.drawRoundedRect(QRectF(2.5, 5.5, 13, 9.5), 2, 2)
        painter.drawLine(QPointF(3, 5.5), QPointF(7.5, 3.5))
    elif kind == 'graph':
        painter.setPen(QPen(QColor(theme.AQUA), 1.3))
        painter.drawLine(QPointF(5, 9), QPointF(13, 4.5))
        painter.drawLine(QPointF(5, 9), QPointF(13, 13.5))
        painter.setBrush(QColor(theme.AQUA))
        for x, y in ((4.5, 9), (13.5, 4.5), (13.5, 13.5)):
            painter.drawEllipse(QPointF(x, y), 2.3, 2.3)
    else:
        shade = {'python': theme.SKY, 'text': theme.GOLD}.get(kind, theme.FAINT)
        painter.setPen(QPen(QColor(shade), 1.3))
        painter.setBrush(Qt.NoBrush)
        painter.drawRoundedRect(QRectF(4.5, 2.5, 9, 13), 1.8, 1.8)
        for y in (6.5, 9, 11.5):
            painter.drawLine(QPointF(6.5, y), QPointF(11.5 if y < 11 else 9.5, y))
    if in_use:
        painter.setPen(QPen(QColor(theme.GROUND), 1.2))
        painter.setBrush(QColor(theme.MINT))
        painter.drawEllipse(QPointF(14.5, 14.5), 3, 3)
    painter.end()
    return QIcon(picture)


class Files(QTreeWidget):
    opened = Signal(object)     # A path that was chosen.
    changed = Signal(object)    # Files were made, moved or deleted. Carries a path to show, or None.
    refused = Signal(str)

    def __init__(self, home):
        super().__init__()
        self.home = home
        self.setHeaderHidden(True)
        self.setIndentation(14)
        self.setFont(theme.font(13))
        self.setDragDropMode(QAbstractItemView.InternalMove)
        self.setSelectionMode(QAbstractItemView.SingleSelection)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.customContextMenuRequested.connect(self._menu)
        self.itemSelectionChanged.connect(self._selected)
        self._filling = False
        self.refresh()

    # Reading the disk.

    def refresh(self, select=None):
        open_paths = {item.data(0, PATH) for item in self._items() if item.isExpanded()}
        select = select or self.current()
        self._filling = True
        self.clear()
        in_use = self.home.in_use
        for base, label in ((self.home.root, 'post'), (self.home.examples, 'examples')):
            if base.is_dir():
                top = self._row(self.invisibleRootItem(), base, in_use, label)
                top.setExpanded(True)
                top.setToolTip(0, f'{base}\n' + ('Yours. Every change here is a change on disk.'
                                                  if label == 'post' else 'They come with GRUVE and cannot be changed.'))
        for item in self._items():
            path = item.data(0, PATH)
            if path in open_paths or (select and Path(select) != path and path in Path(select).parents):
                item.setExpanded(True)
            if select and path == Path(select):
                self.setCurrentItem(item)
        self._filling = False

    def _row(self, parent, path, in_use, label=None):
        item = QTreeWidgetItem(parent, [label or path.name])
        item.setData(0, PATH, path)
        graph = self.home.graph_file(path)
        used = in_use is not None and graph is not None and graph == in_use
        kind = ('graph' if graph is not None and (path.is_file() or label is None) else 'folder' if path.is_dir()
                else 'python' if path.suffix == '.py' else 'text' if path.suffix in ('.md', '.txt') else 'other')
        item.setIcon(0, icon(kind, used))
        locked = self.home.read_only(path)
        flags = Qt.ItemIsEnabled | Qt.ItemIsSelectable
        if not locked and label is None:
            flags |= Qt.ItemIsDragEnabled
        if not locked and path.is_dir():
            flags |= Qt.ItemIsDropEnabled
        item.setFlags(flags)
        if used:
            shown = item.font(0)
            shown.setBold(True)
            item.setFont(0, shown)
            item.setForeground(0, QColor(theme.MINT))
            item.setToolTip(0, 'Dictation uses this post-processor.')
        elif label is None:
            item.setToolTip(0, self.home.shown(path))
        if path.is_dir():
            entries = [entry for entry in path.iterdir() if not entry.name.startswith(('.', '__pycache__'))
                       and entry.name != 'in-use']
            for entry in sorted(entries, key=lambda e: (e.is_file(), e.name != GRAPH_FILE, e.name.lower())):
                self._row(item, entry, in_use)
        return item

    def _items(self):
        found, todo = [], [self.invisibleRootItem()]
        while todo:
            item = todo.pop()
            for index in range(item.childCount()):
                found.append(item.child(index))
                todo.append(item.child(index))
        return found

    def current(self):
        item = self.currentItem()
        return item.data(0, PATH) if item else None

    def select(self, path):
        for item in self._items():
            if item.data(0, PATH) == path:
                self._filling = True
                self.setCurrentItem(item)
                self.scrollToItem(item)
                self._filling = False
                return

    def _selected(self):
        if not self._filling and self.current() is not None:
            self.opened.emit(self.current())

    # Changing the disk.

    def dropEvent(self, event):
        moved = self.currentItem()
        target = self.itemAt(event.position().toPoint())
        event.ignore()
        if moved is None or target is None:
            return
        folder = target.data(0, PATH)
        folder = folder if folder.is_dir() else folder.parent
        self.move_into(moved.data(0, PATH), folder)

    def move_into(self, path, folder):
        try:
            if folder == path.parent:
                return
            self.changed.emit(self.home.move(path, folder))
        except (OSError, ValueError) as error:
            self.refused.emit(str(error))

    def folder_for_new(self):
        """Where a new file goes: the chosen folder, or the folder of the chosen file, if it is yours."""
        path = self.current() or self.home.root
        folder = path if path.is_dir() else path.parent
        return self.home.root if self.home.read_only(folder) else folder

    def _ask(self, title, label, value=''):
        name, ok = QInputDialog.getText(self, title, label, text=value)
        return name.strip() if ok and name.strip() else None

    def new(self, kind, name=None, folder=None):
        """Make a post-processor, a file of nodes, a text file or a folder, and show it."""
        folder = folder or self.folder_for_new()
        asked = {'graph': ('New post-processor', 'Its name, as you will write it in other graphs:', 'mine'),
                 'node': ('New file of nodes', 'The name of its first function:', 'my_node'),
                 'text': ('New text file', 'Its name:', 'prompt.md'),
                 'folder': ('New folder', 'Its name:', 'shared')}[kind]
        name = name or self._ask(*asked)
        if not name:
            return None
        try:
            if kind in ('graph', 'node') and not name.isidentifier():
                raise ValueError(f'{name!r} cannot be used as a name in a graph. Use letters, digits and _.')
            if kind == 'graph':
                (folder / name).mkdir()
                made = folder / name / GRAPH_FILE
                made.write_text(NEW_GRAPH, encoding='utf-8')
            elif kind == 'node':
                made = folder / f'{name}.py'
                if made.exists():
                    raise FileExistsError(f'{folder.name} already has {made.name}')
                made.write_text(NEW_NODE.format(name=name), encoding='utf-8')
            elif kind == 'text':
                made = folder / name
                if made.exists():
                    raise FileExistsError(f'{folder.name} already has {name}')
                made.write_text('', encoding='utf-8')
            else:
                made = folder / name
                made.mkdir()
        except (OSError, ValueError) as error:
            self.refused.emit(str(error))
            return None
        self.home.forget()
        self.changed.emit(made)
        return made

    def rename(self, path, name=None):
        name = name or self._ask('Rename', 'New name:', path.name)
        if not name or name == path.name:
            return None
        target = path.with_name(name)
        try:
            if self.home.read_only(path):
                raise PermissionError('An example cannot be renamed')
            if target.exists():
                raise FileExistsError(f'There is already {name}')
            was_used = self.home.in_use is not None and self.home.graph_file(path) == self.home.in_use
            path.rename(target)
            if was_used:
                self.home.use(self.home.graph_file(target))
        except OSError as error:
            self.refused.emit(str(error))
            return None
        self.home.forget()
        self.changed.emit(target)
        return target

    def delete(self, path):
        try:
            self.home.trash(path)
        except OSError as error:
            self.refused.emit(str(error))
            return
        self.changed.emit(None)

    def duplicate(self, path):
        try:
            self.changed.emit(self.home.duplicate(path, None if self.home.read_only(path) else path.parent))
        except OSError as error:
            self.refused.emit(str(error))

    def _menu(self, point):
        item = self.itemAt(point)
        path = item.data(0, PATH) if item else self.home.root
        menu = self.menu_for(path)
        menu.exec(self.viewport().mapToGlobal(point))

    def menu_for(self, path):
        menu = QMenu(self)
        top = path in (self.home.root, self.home.examples)
        locked = self.home.read_only(path)
        if item := next((i for i in self._items() if i.data(0, PATH) == path), None):
            self.setCurrentItem(item)
        menu.addAction('New post-processor…', lambda: self.new('graph'))
        menu.addAction('New file of nodes…', lambda: self.new('node'))
        menu.addAction('New text file…', lambda: self.new('text'))
        menu.addAction('New folder…', lambda: self.new('folder'))
        if not top:
            menu.addSeparator()
            graph = self.home.graph_file(path)
            if graph is not None and not locked:
                used = self.home.in_use == graph
                menu.addAction('Stop using it for dictation' if used else 'Use for dictation',
                               lambda: (self.home.use(None if used else graph), self.changed.emit(path)))
            menu.addAction('Duplicate into post' if locked else 'Duplicate', lambda: self.duplicate(path))
            if not locked:
                menu.addAction('Rename…', lambda: self.rename(path))
                menu.addAction('Delete', lambda: self.delete(path))
        return menu
