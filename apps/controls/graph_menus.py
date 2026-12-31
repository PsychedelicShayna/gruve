"""Every context menu in Studio, from one builder and in one order.

A menu holds only actions for the thing that was clicked. Its groups always come in the same
order, with a divider between them: open or run, add, settings, rename and copy, and remove last.
No menu lists file paths at its top level. Other folders' files sit in a submenu per folder.
"""
from dataclasses import dataclass, field
import os
from pathlib import Path

from PySide6.QtCore import QPoint, QRect, QRectF, Qt, QTimer
from PySide6.QtGui import QColor, QPainter
from PySide6.QtWidgets import QLabel, QMenu, QWidgetAction

from ...post.diagram import Wire
from .graph_code import file_icon
from .theme import GLYPHS, MUTED, RED, font

WIDE = 280  # A name in a menu is shortened in the middle beyond this many pixels.

# A submenu is a window of its own and does not always take the page's style, so each menu carries it.
LOOK = """
QMenu { background:#1d2633; color:#eaf1ff; border:1px solid #414f61; padding:4px; }
QMenu::item { padding:5px 22px 5px 10px; border-radius:5px; }
QMenu::item:disabled { color:#788699; }
QMenu::item:selected { background:#315052; color:#cbfff0; }
QMenu::separator { height:1px; background:#33415a; margin:4px 6px; }
QMenu::right-arrow { width:8px; height:8px; margin-right:6px; }
"""


@dataclass
class Item:
    title: str
    run: object = None
    key: str = ""
    enabled: bool = True
    danger: bool = False
    header: bool = False  # A caption that says what the names under it do.
    name: bool = False    # The caption of a whole menu: the thing that was clicked, as it is written.
    sub: list = field(default_factory=list)  # Groups of a submenu.
    icon: object = None


class Menu(QMenu):
    """A menu that paints its destructive actions in red, also while they are highlighted."""

    def __init__(self, parent):
        super().__init__(parent)
        self.danger = set()
        self.setFont(font(13))
        self.setStyleSheet(LOOK)

    def paintEvent(self, event):
        super().paintEvent(event)
        if not self.danger:
            return
        with QPainter(self) as painter:
            painter.setRenderHint(QPainter.Antialiasing)
            painter.setFont(self.font())
            for action in self.danger:
                area = QRectF(self.actionGeometry(action))
                hot = action is self.activeAction()
                painter.setPen(Qt.NoPen)
                painter.setBrush(QColor("#472b33" if hot else "#1d2633"))
                painter.drawRoundedRect(area, 5, 5)
                painter.setPen(QColor("#ffc2bc" if hot else RED))
                title, _, key = action.text().partition("\t")
                painter.drawText(area.adjusted(10, 0, -12, 0), Qt.AlignVCenter | Qt.AlignLeft,
                                 title.replace("&&", "&"))
                if key:
                    # Where Qt puts every other shortcut of this menu: one column, as wide as the longest.
                    metrics = painter.fontMetrics()
                    column = max(metrics.horizontalAdvance(other.text().partition("\t")[2])
                                 for other in self.actions())
                    painter.setPen(QColor("#d9a19c"))  # Readable beside the red title, on both fills.
                    painter.drawText(area.adjusted(area.width() - 23 - column, 0, 0, 0),
                                     Qt.AlignVCenter | Qt.AlignLeft, key)


def frame_of(widget):
    window = widget.window()
    return QRect(window.mapToGlobal(QPoint(0, 0)), window.size())


def clamp(menu, x, y, bounds, *, flip_x=None, flip_y=None):
    """Keep a menu inside the window. At an edge it opens to the other side."""
    size = menu.sizeHint()
    if x + size.width() > bounds.right():
        x = (flip_x if flip_x is not None else bounds.right()) - size.width()
    if y + size.height() > bounds.bottom():
        y = flip_y - size.height() if flip_y is not None else bounds.bottom() - size.height()
    return QPoint(max(x, bounds.left()), max(y, bounds.top()))


def fill(menu, groups, bounds):
    first = True
    for group in groups:
        group = [item for item in group if item]
        if not group:
            continue
        if not first:
            menu.addSeparator()
        first = False
        for item in group:
            metrics = menu.fontMetrics()
            title = metrics.elidedText(item.title, Qt.ElideMiddle, WIDE).replace("&", "&&")
            if item.header or item.name:
                caption = QLabel(metrics.elidedText(item.title, Qt.ElideMiddle, WIDE) if item.name
                                 else item.title.upper())
                caption.setFont(font(12, 600) if item.name else font(11, 700, spacing=1.2))
                caption.setStyleSheet(f"background:transparent; color:{'#c9d4e3' if item.name else MUTED}; "
                                      f"padding:{'5px 10px 5px 7px' if item.name else '6px 10px 3px 7px'}")
                action = QWidgetAction(menu)
                action.setDefaultWidget(caption)
                action.setEnabled(False)
                menu.addAction(action)
                continue
            if item.sub:
                child = Menu(menu)
                child.setTitle(title)
                fill(child, item.sub, bounds)
                child.setEnabled(not child.isEmpty())
                if item.icon is not None:
                    child.setIcon(item.icon)
                menu.addMenu(child)
                child.aboutToShow.connect(lambda child=child, parent=menu: QTimer.singleShot(
                    0, child, lambda: settle(child, parent, bounds)))
                continue
            action = menu.addAction(title + ("\t" + item.key if item.key else ""))
            action.setEnabled(item.enabled and item.run is not None)
            if item.icon is not None:
                action.setIcon(item.icon)
            if item.danger:
                menu.danger.add(action)
            if item.run is not None:
                action.triggered.connect(lambda _=False, run=item.run: run())


def settle(child, parent, bounds):
    """Qt places a submenu by the screen. Move it back inside the window."""
    area = child.geometry()
    x, y = area.x(), area.y()
    if area.right() > bounds.right():
        x = parent.geometry().left() - area.width() + 4
    if area.bottom() > bounds.bottom():
        y = bounds.bottom() - area.height()
    target = QPoint(max(x, bounds.left()), max(y, bounds.top()))
    if target != area.topLeft():
        child.move(target)


def show(page, groups, where, *, above=False):
    """Open a menu at a global point. `above` puts its lower edge there, as for a bar at the bottom."""
    bounds = frame_of(page)
    menu = Menu(page)
    menu.setAttribute(Qt.WA_DeleteOnClose)
    fill(menu, groups, bounds)
    if menu.isEmpty():
        menu.deleteLater()
        return None
    popup(menu, where, bounds, above=above)
    return menu


def popup(menu, where, bounds, *, above=False):
    menu.ensurePolished()
    y = where.y() - menu.sizeHint().height() if above else where.y()
    menu.popup(clamp(menu, where.x(), y, bounds, flip_x=where.x(), flip_y=None if above else where.y()))


# What each menu holds ------------------------------------------------------------------------


def named(diagram, key):
    """A node as the canvas titles it."""
    b = diagram.names[key]
    return {"source": "Transcript", "paste": "Paste"}.get(b.kind, b.name)


def landing(page, where, origin, folder):
    """Say where a new node goes, before a kind is chosen."""
    if folder is not None:
        return f"New in {folder.name}"
    diagram = page.canvas.diagram
    if isinstance(origin, tuple):
        return "Add on this wire"
    if origin is not None and where == "branch":
        return f"Add as a branch of {named(diagram, origin)}"
    if origin is not None:
        return f"Add {'before' if diagram.names[origin].kind == 'paste' else 'after'} {named(diagram, origin)}"
    return f"Add to {page.doc.path.parent.name}, unconnected"


def node_list(page, *, where, origin=None, point=None, folder=None, prompt=False, heading=False):
    """The one list of things that can be added, for a graph position or for a folder."""
    def new(kind):
        if folder is not None:
            return lambda: page.flush(lambda: page.new_file(kind, folder=folder))
        return lambda: page.flush(lambda: page.new_file(kind, where=where, origin=origin, point=point))

    def take(path):
        if folder is not None:
            return lambda: page.flush(lambda: page.copy_file(path, folder))
        return lambda: page.flush(lambda: page.attach(path, where=where, origin=origin, point=point))

    first = [Item("New Python function…", new("function")), Item("New model call…", new("model")),
             Item("New decision score…", new("score"))]
    if prompt:
        first.append(Item("New prompt…", new("prompt")))
    here = folder or (page.doc.path.parent if page.doc else None)
    groups, loose = {}, []
    for entry in page.items:
        path = entry.path
        if entry.folder or path.parent == here or not page.is_node(entry):
            continue
        if path.parent == page.root:
            loose.append(Item(path.name, take(path), icon=file_icon(path)))
        else:
            name = str(path.parent.relative_to(page.root))
            groups.setdefault(name, []).append(Item(path.name, take(path), icon=file_icon(path)))
    second = [Item("Copy from another post-processor", sub=[[Item(name, sub=[files]) for name, files in groups.items()]]),
              Item("Add a loose file", sub=[loose]) if loose else None]
    third = []
    if folder is None and page.doc and page.doc.graph and not page.drawing_error and \
            not any(b.kind == "paste" for b in page.canvas.diagram.boxes):
        third.append(Item("Paste into the original window", lambda: page.flush(
            lambda: page.attach(None, where=where, origin=origin, point=point, paste=True))))
    top = [[Item(landing(page, where, origin, folder), name=True)]] if heading else []
    return [*top, first, second, third]


def canvas(page, key, point):
    """Blank canvas, a node or a wire. `point` is in the scene, or None for the keyboard."""
    d, view = page.doc, page.canvas
    if not d.graph or page.drawing_error:
        return []
    diagram = view.diagram
    act = lambda op, data: (lambda: page.diagram_action(op, data))
    locked = d.readonly
    if key is None:
        return [[Item(f"Graph of {d.path.parent.name}", name=True)],
                [] if locked else [Item("Add node here", sub=node_list(page, where="free", point=point))],
                [Item("Zoom to fit", view.fit, "F"), Item("Tidy layout", page.arrange_nodes)]]
    if isinstance(key, tuple):
        target = diagram.names[key[0]]
        if locked:
            return []
        wire = target.wires[key[1]]
        return [[Item(f"{named(diagram, wire.name)} → {named(diagram, key[0])}", name=True)],
                [Item("Insert node on wire", sub=node_list(page, where="after", origin=key))],
                [Item("Output port…", page.inputs.rename_port),
                 Item("Input order…", page.inputs.order_wires, enabled=len(target.wires) > 1)],
                [Item("Disconnect", act("remove", key), "Del", danger=True)]]
    b = diagram.names[key]
    function = b.kind == "node"
    run, add, settings, names, remove = [], [], [], [], []
    if function:
        nested = page.is_nested(b)
        run = [Item("Enter graph" if nested else "Open code", act("open", key), "Enter"),
               Item("Test this node", act("trial", key)),
               Item("Chat about this node", lambda: page.chat_about_node(key)),
               Item("Find uses", act("uses", key))]
    if not locked:
        add.append(Item("Insert before" if b.kind == "paste" else "Insert after",
                        sub=node_list(page, where="after", origin=key)))
        add.append(Item("Add branch", sub=node_list(page, where="branch", origin=key)))
        if b.kind != "source":
            others = [Item(named(diagram, other.name), act("connect", (other.name, b.name))) for other in diagram.boxes
                      if other != b and Wire(other.name) not in b.wires]
            add.append(Item("Connect from", sub=[others]))
            # One wording, and a tick when it is on, as in the inspector under the graph.
            settings = [Item("Return this result", page.inputs.toggle,
                             GLYPHS["check"] if b.name in diagram.outputs else "")]
            names.append(Item("Rename…", act("rename", key), "F2"))
        if function:
            names.append(Item("Duplicate", act("duplicate", key), "Ctrl+D"))
    if not locked and b.kind != "source":
        remove = [Item("Remove from graph", act("remove", key), "Del", danger=True)]
    return [[Item(named(diagram, key), name=True)], run, add, settings, names, remove]


def tree(page, rows):
    """Empty space, the loose files heading, one folder, one file, a loose file, or several rows."""
    do = lambda name, *args: (lambda: page.flush(lambda: getattr(page, name)(*args)))
    refresh = [Item("Refresh from disk", do("refresh_from_disk"))]
    if rows == "loose":
        return [[Item("Loose files", name=True)], [Item("Sort into folders…", do("tidy"))], refresh]
    if not rows:
        return [[Item("Library", name=True)], [Item("New post-processor…", lambda: page.new_processor())], refresh]
    if len(rows) > 1:
        paths = [row.path for row in rows]
        saved = all(row.entry for row in rows)
        return [[Item(f"{len(rows)} items", name=True)],
                [Item(f"Chat about {len(rows)} items", lambda: page.chat_about(paths))],
                [Item(f"Move {len(rows)} items to Trash", do("trash", tuple(rows)), "Del", enabled=saved, danger=True)]]
    row, = rows
    path, entry = row.path, row.entry
    whole = row.role in ("processor", "folder")
    title = [Item(path.name + ("/" if whole else ""), name=True)]
    chat = Item("Chat about this folder" if whole else "Chat about this file", lambda: page.chat_about([path]))
    if entry is None:  # A draft that Save has not written yet.
        return [title, [Item("Open", do("open_path", path), "Enter"), chat],
                [Item("Discard this draft…", do("discard_changes", path), danger=True)]]
    edited = any((d.dirty or d.pending) and not d.readonly and (p == path or p.is_relative_to(path))
                 for p, d in page.docs.items())
    undo = [Item("Discard unsaved changes…", do("discard_changes", path))] if edited else []
    trash = [Item("Move to Trash", do("trash", (row,)), "Del", danger=True)]
    if whole:
        name = page.selectable(path)
        active = page.active_path == path
        return [title,
                [Item("Open", do("open_path", path), "Enter"),
                 Item("In use for dictation" if active else "Use for dictation",
                      do("use_for_dictation", name), enabled=bool(name) and not active),
                 chat],
                [Item("New in this folder", sub=node_list(page, where=None, folder=path, prompt=True)),
                 Item("Edit recording steps…", lambda: page.edit_named(name)) if name and row.role == "folder" else None],
                [Item("Rename…", do("rename", path), "F2"),
                 Item("Clone…", lambda: page.clone(path), "Ctrl+D", enabled=row.role == "processor")],
                undo, trash]
    if entry.kind in ("Link", "Protected"):
        return []
    runs = page.is_node(entry)
    first = [Item("Open", do("open_path", path), "Enter"), Item("Test this file", do("test_path", path), enabled=runs),
             chat, Item("Find uses", do("show_uses", path))]
    if row.role == "graph":
        # Its name is what makes the folder a post-processor, so it is not renamed, copied or removed alone.
        first[1] = Item("Test this graph", do("test_path", path))
        return [title, first, undo]
    names = [Item("Rename…", do("rename", path), "F2"), Item("Duplicate", do("duplicate_file", path), "Ctrl+D")]
    if getattr(row, "loose", False):
        folders = [Item(item.path.name, do("move_into", (entry,), item.path))
                   for item in page.sidebar.tree.items.values() if item.role in ("processor", "folder") and item.entry
                   and item.path.parent == page.root]
        return [title, first,
                [Item("Make a post-processor…", lambda: page.clone(path), enabled=runs),
                 Item("Move into", sub=[folders])],
                names, undo, trash]
    graph = page.doc if page.doc and page.doc.graph and not page.doc.readonly and not page.drawing_error else None
    add = []
    if graph and path != graph.path:
        used = any(b.path and Path(os.path.abspath(graph.path.parent / b.path)) == path
                   for b in page.canvas.diagram.boxes)
        add = [Item("Add to graph again" if used else "Add to graph", do("attach_free", path), enabled=runs)]
    return [title, first, add, names, undo, trash]


def tab(page, path):
    """A tab's menu: what the same file offers in Files, without the ways to rename or remove it."""
    doc = page.docs.get(path)
    inside = path.is_relative_to(page.root)
    do = lambda name, *args: (lambda: page.flush(lambda: getattr(page, name)(*args)))
    edited = bool(doc and (doc.dirty or doc.pending) and not doc.readonly)
    first = []
    if inside:
        entry = next((entry for entry in page.items if entry.path == path), None)
        graph = bool(doc and doc.graph)
        runs = graph or bool(entry and page.is_node(entry))
        first = [Item("Test this graph" if graph else "Test this file", do("test_path", path), enabled=runs),
                 Item("Chat about this file", lambda: page.chat_about([path])),
                 Item("Find uses", do("show_uses", path))]
    return [[Item(path.name, name=True)], first,
            [Item("Reveal in Files", lambda: page.reveal(path))] if inside else [],
            [Item("Discard unsaved changes…", do("discard_changes", path))] if edited else []]
