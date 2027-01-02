"""The folder of the post-processors, shown as it is on disk.

Nothing is invented here: a row is a file or a folder, and moving a row moves the file. The only
mark is the kind of a file, taken from what it contains: a post-processor, a file of nodes, a text.
"""
import keyword
import os
from pathlib import Path

from PySide6.QtCore import QPointF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QIcon, QPainter, QPen, QPixmap
from PySide6.QtWidgets import QAbstractItemView, QInputDialog, QMenu, QTreeWidget, QTreeWidgetItem

from ...shape.post import prelude
from ...shape.post.folders import EXAMPLES, NEW_GRAPH, NEW_NODE
from . import theme
from .using import left_behind

PATH = Qt.UserRole
KINDS = {'folder': 'A folder.', 'graph': 'A post-processor.', 'python': 'Python that gives nodes to the post-processors '
         'beside and below it.', 'text': 'Text. A post-processor beside or below reads it with asset("…").', 'other': ''}
ASKED = {'graph': ('New post-processor', 'Its name:', 'cleanup'),
         'node': ('New file of nodes', 'The name of its first function:', 'my_node'),
         'text': ('New text file', 'Its name:', 'prompt.md'),
         'folder': ('New folder', 'Its name:', 'work')}


def usable(name, as_node):
    """The name, if a Python file may have it. A post-processor is a node under its name, so it may
    not take the name of a node that is already there for every graph."""
    if not name.isidentifier() or keyword.iskeyword(name):
        raise ValueError(f'{name!r} cannot be used as a name in a graph. Use letters, digits and _.')
    if as_node and (name in prelude.__all__ or name in ('heard', 'unwired')):
        raise ValueError(f'{name} is already the name of something that comes with GRUVE. Choose another name.')
    return name


def icon(kind):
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
    painter.end()
    return QIcon(picture)


def folder_state(root):
    """Everything the tree would show with when it last changed, to tell that another program has been here."""
    found = []
    for folder, folders, names in os.walk(root):
        folders[:] = [name for name in folders if not name.startswith('.') and name != '__pycache__']
        for name in (*folders, *names):
            try:
                info = os.stat(os.path.join(folder, name))
            except OSError:
                continue
            if not name.startswith('.'):
                found.append((folder, name, info.st_mtime_ns, info.st_size))
    return sorted(found)


def _files_at(path):
    """The Python files that go where `path` goes: itself, or all that a folder holds."""
    return sorted(path.rglob('*.py')) if path.is_dir() else [path]


class Files(QTreeWidget):
    opened = Signal(object)     # A file that was chosen.
    changed = Signal(object)    # Files were made, moved or deleted. Carries a path to show, or None.
    moved = Signal(object, object)   # A file or folder now has another path: (old, new). Sent before `changed`.
    refused = Signal(str)
    use_wanted = Signal(object)  # A post-processor to put to use.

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
        self._shown = None   # The file the window shows: the row that is marked when no menu is open.
        self.refresh()

    # Reading the disk.

    def refresh(self, select=None):
        open_paths = {item.data(0, PATH) for item in self._items() if item.isExpanded()}
        select = select or self.current()
        self._filling = True
        self.clear()
        if self.home.root.is_dir():
            self._fill(self.invisibleRootItem(), self.home.root)
        for item in self._items():
            path = item.data(0, PATH)
            if path in open_paths or (select and path in Path(select).parents):
                item.setExpanded(True)
            if select and path == Path(select):
                self.setCurrentItem(item)
        self._filling = False

    def _fill(self, parent, folder):
        entries = [entry for entry in folder.iterdir() if not entry.name.startswith('.') and entry.name != '__pycache__']
        for path in sorted(entries, key=lambda entry: (entry.is_file(), entry.name.lower())):
            item = QTreeWidgetItem(parent, [path.name])
            item.setData(0, PATH, path)
            kind = self.home.kind(path)
            item.setIcon(0, icon(kind))
            item.setToolTip(0, f'{path}\n{KINDS[kind]}'.strip())
            item.setFlags(Qt.ItemIsEnabled | Qt.ItemIsSelectable | Qt.ItemIsDragEnabled
                          | (Qt.ItemIsDropEnabled if path.is_dir() else Qt.NoItemFlags))
            if path.is_dir():
                self._fill(item, path)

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
        """Mark the row of the file the window shows, without opening it again."""
        self._shown = path
        item = next((item for item in self._items() if item.data(0, PATH) == path), None)
        self._filling = True
        self.setCurrentItem(item)
        if item is not None:
            self.scrollToItem(item)
        self._filling = False

    def _selected(self):
        if not self._filling and self.current() is not None and self.current().is_file():
            self._shown = self.current()
            self.opened.emit(self.current())

    def mousePressEvent(self, event):
        self._filling = event.button() == Qt.RightButton   # A right-click chooses a row for its menu. It opens nothing.
        try:
            super().mousePressEvent(event)
        finally:
            self._filling = False

    # Changing the disk.

    def keyPressEvent(self, event):
        if event.key() == Qt.Key_F2 and self.current() is not None:   # As on the canvas: F2 renames what is chosen.
            self.rename(self.current())
        else:
            super().keyPressEvent(event)

    def dropEvent(self, event):
        moved = self.currentItem()
        target = self.itemAt(event.position().toPoint())
        event.ignore()
        if moved is None:
            return
        folder = target.data(0, PATH) if target is not None else self.home.root   # Below the last row: the home.
        self.move_into(moved.data(0, PATH), folder if folder.is_dir() else folder.parent)

    def move_into(self, path, folder):
        if folder == path.parent:
            return
        was = _files_at(path)
        try:
            target = self.home.move(path, folder)
        except (OSError, ValueError) as error:
            return self.refused.emit(str(error))
        self.moved.emit(path, target)
        self.changed.emit(target)
        self._tell_what_is_left(was)

    def folder_for_new(self):
        """Where a new file goes: the chosen folder, or the folder of the chosen file."""
        path = self.current() or self.home.root
        return path if path.is_dir() else path.parent

    def _ask(self, title, label, value=''):
        name, ok = QInputDialog.getText(self, title, label, text=value)
        return name.strip() if ok and name.strip() else None

    def new(self, kind, name=None, folder=None):
        """Make a post-processor, a file of nodes, a text file or a folder, and show it."""
        folder = folder or self.folder_for_new()
        name = name or self._ask(*ASKED[kind])
        if not name:
            return None
        try:
            if kind in ('graph', 'node'):
                name = usable(name.removesuffix('.py'), kind == 'graph')
            made = folder / (f'{name}.py' if kind in ('graph', 'node') else name)
            if made.exists():
                raise FileExistsError(f'There is already {made.name} here')
            if kind == 'folder':
                made.mkdir()
            else:
                made.write_text({'graph': NEW_GRAPH, 'node': NEW_NODE.format(name=name), 'text': ''}[kind], encoding='utf-8')
        except (OSError, ValueError) as error:
            self.refused.emit(str(error))
            return None
        self.home.forget()
        self.changed.emit(made)
        return made

    def new_from(self, example):
        """Copy an example into the folder. It is the user's file from then on."""
        try:
            made = self.home.duplicate(example, self.folder_for_new())
        except OSError as error:
            self.refused.emit(str(error))
            return None
        self.changed.emit(made)
        return made

    def rename(self, path, name=None):
        name = name or self._ask('Rename', 'New name:', path.name)
        if not name or name == path.name:
            return None
        if path.is_file() and not Path(name).suffix:
            name += path.suffix
        target = path.with_name(name)
        was = _files_at(path)
        try:
            if self.home.is_graph(path):
                usable(target.stem, True)
            if target.exists():
                raise FileExistsError(f'There is already {name} here')
            path.rename(target)
        except (OSError, ValueError) as error:
            self.refused.emit(str(error))
            return None
        self.home.forget()
        self.moved.emit(path, target)
        self.changed.emit(target)
        self._tell_what_is_left(was)
        return target

    def delete(self, path):
        was = _files_at(path)
        try:
            self.home.trash(path)
        except OSError as error:
            self.refused.emit(str(error))
            return
        self.changed.emit(None)
        self._tell_what_is_left(was)

    def _tell_what_is_left(self, gone):
        """Post-processors that dictation runs were renamed, moved or deleted: say what dictation still has."""
        if left := next(filter(None, (left_behind(self.home, path) for path in gone)), ''):
            self.refused.emit(left)

    def duplicate(self, path):
        try:
            self.changed.emit(self.home.duplicate(path))
        except OSError as error:
            self.refused.emit(str(error))

    def _menu(self, point):
        item = self.itemAt(point)
        self.menu = self.menu_for(item.data(0, PATH) if item else None)
        # Once the menu is gone the mark is on the file that is shown again, whatever was done.
        self.menu.aboutToHide.connect(lambda: QTimer.singleShot(0, lambda: self.select(self._shown)))
        self.menu.popup(self.viewport().mapToGlobal(point))

    def add_new(self, menu):
        """The ways to make a file, as entries of `menu`."""
        menu.addAction('New post-processor…', lambda: self.new('graph'))
        examples = theme.submenu(menu, 'New from an example')
        for example in sorted(EXAMPLES.glob('*.py')):
            about = (example.read_text(encoding='utf-8').split('"""')[1:2] or [''])[0].strip().split('\n')[0]
            examples.addAction(f'{example.stem}    {about}', lambda e=example: self.new_from(e))
        menu.addSeparator()
        menu.addAction('New file of nodes…', lambda: self.new('node'))
        menu.addAction('New text file…', lambda: self.new('text'))
        menu.addAction('New folder…', lambda: self.new('folder'))

    def menu_for(self, path):
        """What can be done with a row, or with the folder itself for None."""
        menu = QMenu(self)
        if path is None:
            self.clearSelection()
            self.setCurrentItem(None)
        elif item := next((i for i in self._items() if i.data(0, PATH) == path), None):
            self._filling = True     # A right-click chooses the row without opening the file.
            self.setCurrentItem(item)
            self._filling = False
        if path is not None:
            if self.home.is_graph(path):
                menu.addAction('Use…', lambda: self.use_wanted.emit(path))
            menu.addAction('Duplicate', lambda: self.duplicate(path))
            menu.addAction('Rename…', lambda: self.rename(path))
            menu.addAction('Delete', lambda: self.delete(path))
            menu.addSeparator()
        self.add_new(menu)
        return menu
