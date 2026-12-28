"""The menus of the right mouse button: on files, functions, the canvas, a node, a wire, and where two wires meet."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence
from PySide6.QtWidgets import QMenu

from gruve.nodes.folder import LIBRARY_FILE, find_examples

from .canvas import Spot
from .look import font


class Menu(QMenu):
    """A menu that is thrown away once it was used."""

    def __init__(self, window):
        super().__init__(window)
        self.setAttribute(Qt.WA_DeleteOnClose)
        self.setToolTipsVisible(True)
        self.setFont(font(13))

    def add(self, title, work, *, keys="", is_enabled=True, tip=""):
        action = self.addAction(title.replace("&", "&&"))
        action.triggered.connect(lambda: work())
        action.setEnabled(is_enabled)
        if keys:
            action.setShortcut(QKeySequence(keys))
            action.setShortcutVisibleInContextMenu(True)
        if tip:
            action.setToolTip(tip)
        return action

    def add_list(self, title, rows, *, tip=""):
        """A menu inside of this one, from (title, what to do) and maybe a tip. Without rows it cannot be opened."""
        inner = self.addMenu(title)
        inner.setToolTipsVisible(True)
        inner.setFont(font(13))
        for said, work, *more in rows:
            action = inner.addAction(said.replace("&", "&&"))
            action.triggered.connect(lambda _=False, work=work: work())
            action.setToolTip("".join(more))
        inner.setEnabled(bool(rows))
        inner.menuAction().setEnabled(bool(rows))
        if tip:
            inner.menuAction().setToolTip(tip)
        return inner


# Files -------------------------------------------------------------------------------------


def add_new_rows(menu, window, folder=""):
    filing = window.filing
    menu.add("New post-processor…", lambda: filing.create("post-processor", folder), keys="Ctrl+N")
    menu.add("New functions file…", lambda: filing.create("python", folder))
    menu.add("New prompt…", lambda: filing.create("text", folder))
    menu.add("New folder…", lambda: filing.create("folder", folder))


def add_examples(menu, window):
    menu.add_list("Examples", [(one.title, lambda one=one: window.filing.add_example(one), one.doc)
                               for one in find_examples()], tip="Copy one into your folder, to try it and to change it")


def make_new_menu(window):
    menu = Menu(window)
    add_new_rows(menu, window)
    menu.addSeparator()
    add_examples(menu, window)
    return menu


def add_graph_row(menu, window, path, function):
    menu.add("Add to the graph", lambda: window.add_function(path, function), is_enabled=bool(window.wiring.graph))


def make_uses_rows(window, uses):
    return [(f"{path}, line {line}: {text[:70]}", lambda path=path, line=line: window.open_place(path, line))
            for path, line, text in uses]


def make_tree_menu(window, row):
    """The menu for a Row of the files, or for the empty space below them."""
    menu, filing = Menu(window), window.filing
    if row is None or row.kind == "folder":
        add_new_rows(menu, window, row.path if row else "")
        menu.addSeparator()
        if row is None:
            add_examples(menu, window)
            menu.add_list("Restore deleted", [(filing.describe_deleted(one), lambda one=one: filing.restore(one))
                                              for one in window.folder.find_deleted()])
            return menu
    elif row.kind == "function":
        menu.add("Show in the source", lambda: window.choose_row(row, focuses=True))
        if not window.is_on_canvas(row.path, row.function):
            add_graph_row(menu, window, row.path, row.function)
    else:
        entry = window.folder.describe(row.path)
        if row.path.endswith(".py"):
            menu.add("New function…", lambda: filing.create_function(row.path))
            menu.add("New graph…", lambda: filing.create_graph(row.path))
            menu.addSeparator()
        window.dictating.add_rows(menu, row.path, entry.kind == "post-processor")
    if row.kind != "folder":
        menu.add_list("Show uses", make_uses_rows(window, window.folder.find_uses(row.path, row.function or None)))
        menu.addSeparator()
    menu.add("Rename…", lambda: filing.rename(row), keys="F2")
    if row.kind != "function":
        menu.add("Duplicate", lambda: filing.duplicate(row.path))
        menu.add_list("Move to", [(folder or "The top folder", lambda folder=folder: filing.move_into(row.path, folder))
                                  for folder in filing.find_folders(row.path)])
    menu.add("Delete", lambda: filing.delete(row), keys="Del")
    return menu


def make_library_menu(window, function):
    menu = Menu(window)
    add_graph_row(menu, window, str(LIBRARY_FILE), function)
    menu.add("Show its code", lambda: window.show_library(function))
    return menu


# The canvas --------------------------------------------------------------------------------


def make_blank_menu(window, spot, at):
    menu, canvas = Menu(window), window.canvas
    menu.add("Add node…", lambda: window.ask_node(spot, at), keys="A")
    menu.add("New function…", lambda: window.ask_function(spot))
    groups = {}
    for choice in window.list_choices():
        groups.setdefault(choice.path, []).append(choice)
    library = groups.pop(LIBRARY_FILE, [])
    here = groups.pop(window.wiring.file, [])

    def list_rows(choices):
        return [(choice.title, lambda choice=choice: window.wiring.add(choice, spot)) for choice in choices]
    menu.add_list("Add from this file", list_rows(here))
    others = menu.add_list("Add from other files", [])
    for path, choices in groups.items():
        inner = others.addMenu(str(path))
        inner.setFont(font(13))
        for title, work in list_rows(choices):
            inner.addAction(title).triggered.connect(lambda _=False, work=work: work())
    others.menuAction().setEnabled(bool(groups))
    others.setEnabled(bool(groups))
    menu.add_list("Add from the library", list_rows(library))
    menu.addSeparator()
    menu.add("Undo", window.undo, keys="Ctrl+Z")
    menu.add("Redo", window.redo, keys="Ctrl+Shift+Z")
    menu.addSeparator()
    menu.add("Arrange automatically", window.wiring.arrange, is_enabled=bool(canvas.pins),
             tip="Forget where nodes were dragged to")
    menu.add("Show everything", canvas.show_all, keys="F")
    return menu


def make_wire_menu(window, line, at):
    menu, canvas = Menu(window), window.canvas
    menu.add("Insert node…", lambda: window.ask_node(canvas.make_line_spot(line), at))
    menu.add("Disconnect", lambda: window.wiring.disconnect(line.target, line.port), keys="Del")
    return menu


def list_wires(graph, id):
    """Every named output that could go into a node without a circle, as (id, slot, name)."""
    later, waiting = {id}, [id]
    while waiting:
        for user, _ in graph.find_users(waiting.pop()):
            if user not in later:
                later.add(user)
                waiting.append(user)
    for node in graph.nodes.values():
        if node.id not in later:
            for slot, name in enumerate(node.names):
                if name != "_":
                    yield node.id, slot if node.unpacks else None, name


def make_node_menu(window, id, at):
    menu, wiring, canvas = Menu(window), window.wiring, window.canvas
    node, look = wiring.graph.nodes[id], canvas.looks[id]
    found = wiring.find_function(node)
    if look.kind == "graph":
        menu.add("Open this graph", lambda: wiring.enter(id), keys="Enter")
    menu.add("Go to its code", lambda: window.go_to_code(id), keys="" if look.kind == "graph" else "Enter")
    if wiring.is_plain:
        return menu
    does_something = node.kind not in ("input", "return")
    if canvas.cards[id].outs:
        behind = Spot(None, (id, 0 if node.unpacks else None), None)
        menu.add("Add a node behind it…", lambda: window.ask_node(behind, at), keys="A")
    menu.addSeparator()
    names = [(slot, name) for slot, name in enumerate(node.names) if name != "_"]
    if len(names) > 1:
        menu.add_list("Rename wire", [(name, lambda slot=slot: window.rename_wire(id, slot)) for slot, name in names])
    elif canvas.cards[id].outs:
        menu.add("Rename wire…", lambda: window.rename_wire(id, names[0][0] if names else 0), keys="F2")
    if does_something and look.kind != "effect":
        menu.add_list("If it brings nothing, use", [
            (name, lambda source=source, slot=slot: wiring.edit(lambda sketch: sketch.fall_back(id, source, slot)))
            for source, slot, name in list_wires(wiring.graph, id)] if not node.unpacks else [],
            tip="Adds `or` behind it")
    if node.kind == "call" and look.kind != "effect" and node.title.rpartition(".")[2] != "within":
        menu.add("Stop waiting after 4 seconds", lambda: wiring.edit(lambda sketch: sketch.limit(id)),
                 is_enabled=not node.unpacks, tip="Puts `within(…, seconds=4)` around it")
    if found and len(found.function.outputs) > 1 and not node.unpacks:
        menu.add("Give each part its own wire",
                 lambda: wiring.edit(lambda sketch: sketch.split(id, found.function.outputs)))
    menu.addSeparator()
    if does_something:
        menu.add("Duplicate", lambda: wiring.edit(lambda sketch: sketch.duplicate(id)), keys="Ctrl+D")
    several = len(canvas.selection) > 1 and id in canvas.selection
    menu.add("Delete these" if several else "Delete", window.delete_selected, keys="Del",
             is_enabled=several or node.kind != "input")
    return menu


def make_join_menu(window, drop):
    """An input has a wire already, and another one was dropped on it."""
    menu, graph = Menu(window), window.wiring.graph
    argument = next(graph.nodes[drop.target].arguments[port.argument]
                    for port in window.canvas.looks[drop.target].ports if port.name == drop.port)
    old = argument.text if len(argument.text) < 30 else "what is there"
    new = graph.find_wire(drop.source, drop.slot) or graph.nodes[drop.source].title
    for title, how in ((f"Replace {old}", "replace"), (f"Use {new}, or {old} if that brings nothing", "new or old"),
                       (f"Use {old}, or {new} if that brings nothing", "old or new"),
                       ("Take whichever comes first", "first")):
        menu.add(title, lambda how=how: window.wiring.join(drop, how))
    return menu
