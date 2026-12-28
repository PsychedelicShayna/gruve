"""The window: files on the left, the graph with its bench in the middle, and the source on the right.

All of them look at the same texts. The open editors hold those, the canvas is drawn from them, and
whatever is selected in one place is shown in the others.
"""
from pathlib import Path
import signal
import sys

from PySide6.QtCore import QPoint, QRectF, QSize, Qt, QTimer
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QApplication, QMainWindow, QSplitter, QVBoxLayout, QWidget

from gruve.apps.editor import EditorServices
from gruve.nodes import now, reader
from gruve.nodes.folder import LIBRARY_FILE, Folder
from gruve.nodes.writer import CannotEdit, is_name

from . import menus
from .bench import Bench
from .buffers import Buffers
from .canvas import Spot
from .choices import Choice, find_library, list_choices, make_choice
from .dictating import Dictating
from .drawing import Drawing
from .filing import Filing
from .look import MUTED, STYLE, box, font, make_button, make_label
from .memory import Memory
from .palette import QuickAdd
from .sheet import Sheet
from .source import SourcePane
from .tree import PROBLEM, FileTree, FunctionList, Row
from .trying import Trying
from .wiring import Wiring, find_main

REREAD = 120  # Milliseconds after the last key.


def make_caption(text, *widgets):
    row = box(gap=4, margin=(12, 10, 8, 2))
    row.addWidget(make_label(text, 12, MUTED, 600), 1)
    for widget in widgets:
        row.addWidget(widget)
    return row


class Window(QMainWindow):
    def __init__(self, options):
        super().__init__()
        self.folder = Folder(options.home)
        self.presets = options.gruve_presets
        self.memory = Memory(self.folder.home)
        self.is_leaving = False
        self.selected_before = []  # The nodes that were selected when somebody clicked into the library.
        self.conflicts = {}   # Files with unsaved changes that somebody else changed, too: path to what to say.
        self.services = EditorServices(libraries=self.find_libraries(), parent=self)
        self.importable = None  # What the files define, as Pyright saw them when it started.
        self.make_parts()
        self.buffers.font_size = self.memory.get("font_size")
        self.connect_parts()
        self.make_shortcuts()
        self.setStyleSheet(STYLE)
        self.setMinimumSize(900, 560)
        self.resize(QSize(*self.memory.get("size", (1600, 960))).boundedTo(self.screen().availableSize()))
        for title, splitter in self.splitters.items():
            splitter.setSizes(self.memory.get(title) or splitter.start)
        QTimer.singleShot(0, self.services.prepare)
        self.dictating.refresh()
        self.list_files()
        self.open_first(options.file)

    # Making ---------------------------------------------------------------------------------

    def make_parts(self):
        self.root = QWidget(objectName="root")
        self.setCentralWidget(self.root)
        self.buffers = Buffers(self.folder, self.services, self.root)
        self.filing = Filing(self)
        self.drawing = Drawing(self.ask_node)
        self.canvas, self.bench, self.source, self.tree = self.drawing.canvas, Bench(), SourcePane(), FileTree()
        self.library = FunctionList(find_library(), LIBRARY_FILE)
        self.wiring = Wiring(self.folder, self.buffers, self.canvas)
        self.trying = Trying(self.folder, self.buffers, self.wiring, self.bench, self.memory, self.say)

        self.new_button = new = make_button("New", self.show_new_menu, "flat",
                                            tip="Create a post-processor, functions, a prompt or a folder")
        files, library = QWidget(), QWidget()
        column = box(files, vertical=True, gap=2, margin=0)
        column.addLayout(make_caption("Files", new))
        column.addWidget(self.tree, 1)
        self.tree.setContentsMargins(8, 0, 8, 0)
        column = box(library, vertical=True, gap=4, margin=0)
        column.addLayout(make_caption("Library"))
        inner = box(vertical=True, margin=(8, 0, 8, 8))
        inner.addWidget(self.library)
        column.addLayout(inner)
        side = self.make_splitter(Qt.Vertical, [files, library], (520, 330))
        side.setMinimumWidth(170)

        middle = self.make_splitter(Qt.Vertical, [self.drawing, self.bench], (560, 330))
        whole = self.make_splitter(Qt.Horizontal, [side, middle, self.source], (230, 800, 570))
        whole.setStretchFactor(1, 1)  # The files keep their width when the window grows.
        whole.setStretchFactor(2, 1)
        self.splitters = {"side": side, "middle": middle, "whole": whole}
        column = QVBoxLayout(self.root)
        column.setContentsMargins(0, 0, 0, 0)
        column.addWidget(whole)
        self.quick_add = QuickAdd(self.root)

    @staticmethod
    def make_splitter(direction, widgets, start):
        splitter = QSplitter(direction)
        for widget in widgets:
            splitter.addWidget(widget)
        splitter.setHandleWidth(3)
        splitter.setChildrenCollapsible(False)
        splitter.start = start
        return splitter

    def connect_parts(self):
        canvas, wiring, source, tree, buffers = self.canvas, self.wiring, self.source, self.tree, self.buffers
        self.soon = QTimer(self, singleShot=True, interval=REREAD)
        self.soon.timeout.connect(self.reread)
        self.counting = QTimer(self, singleShot=True, interval=REREAD)
        self.counting.timeout.connect(self.count_uses)

        canvas.selection_changed.connect(self.follow_selection)
        canvas.opened.connect(self.open_node)
        canvas.add_wanted.connect(self.ask_node)
        canvas.connect_wanted.connect(wiring.connect)
        canvas.disconnect_wanted.connect(wiring.disconnect)
        canvas.menu_wanted.connect(self.show_canvas_menu)
        canvas.moved.connect(wiring.move)
        canvas.dropped.connect(lambda what, spot: self.add_function(what["path"], what["name"], spot))
        wiring.shown.connect(self.show_graph)
        wiring.edited.connect(lambda: self.say(""))
        wiring.refused.connect(lambda text: self.say(text, is_bad=True))
        wiring.join_wanted.connect(lambda drop: menus.make_join_menu(self, drop).popup(drop.at))
        self.quick_add.picked.connect(self.add_choice)
        self.quick_add.closed.connect(canvas.hold)

        source.line_changed.connect(self.rewrite_line)
        source.line_left.connect(self.leave_line)
        source.person_moved.connect(self.follow_cursor)
        source.uses_wanted.connect(self.show_uses)
        source.load_wanted.connect(self.load_from_disk)
        source.keep_wanted.connect(self.keep_ours)
        buffers.changed.connect(self.note_change)
        buffers.saved.connect(lambda _: self.soon.start())
        buffers.save_wanted.connect(lambda path: self.save([path]))
        buffers.disk_changed.connect(self.note_conflict)
        buffers.folder_changed.connect(self.soon.start)
        buffers.refused.connect(lambda text: self.say(text, is_bad=True))
        buffers.leaving.connect(self.leave_source)
        buffers.closed.connect(source.forget)

        tree.chosen.connect(self.choose_row)
        tree.menu_wanted.connect(lambda row, at: menus.make_tree_menu(self, row).popup(at))
        tree.moved.connect(self.filing.move_into)
        tree.delete_wanted.connect(self.filing.delete)
        tree.rename_wanted.connect(self.filing.rename)
        self.library.chosen.connect(self.show_library)
        self.library.added.connect(lambda name: self.add_function(str(LIBRARY_FILE), name))
        self.library.doubled.connect(self.add_from_library)
        self.library.menu_wanted.connect(lambda name, at: menus.make_library_menu(self, name).popup(at))

        self.bench.node_chosen.connect(self.choose_node)
        self.bench.place_chosen.connect(self.open_place)
        self.drawing.went_back.connect(self.go_back)
        self.drawing.file_wanted.connect(lambda: self.show_source(wiring.file, 1))
        self.drawing.problem_chosen.connect(self.go_to_problem)

        self.dictating = Dictating(self)
        buffers.saved.connect(lambda _: self.dictating.refresh())

    def make_shortcuts(self):
        def bind(keys, work, widget=None):
            shortcut = QShortcut(QKeySequence(keys), widget or self)
            shortcut.setContext(Qt.WidgetShortcut if widget else Qt.WindowShortcut)
            shortcut.activated.connect(work)
        bind("Ctrl+S", self.save)
        bind("Ctrl+N", lambda: self.filing.create("post-processor"))
        for keys in ("Ctrl+Return", "Ctrl+Enter", "F5"):
            bind(keys, self.trying.run)
        for keys, work in {"A": self.ask_node, "F": self.canvas.show_all, "Del": self.delete_selected,
                           "Backspace": self.delete_selected, "Ctrl+D": self.duplicate_selected,
                           "F2": self.rename_selected, "Ctrl+Z": self.undo, "Ctrl+Shift+Z": self.redo,
                           "Ctrl+Y": self.redo}.items():
            bind(keys, work, self.canvas)

    def find_libraries(self):
        """What Pyright may read, so that it knows the library and the files next to the one being edited."""
        package = LIBRARY_FILE.parent
        found = {f"gruve/nodes/{one}": package / one for one in ("__init__.py", "library.py", "now.py")}
        if self.folder.home.is_dir():
            for place in self.folder.home.iterdir():
                if self.folder.is_shown(place.name) and (place.is_dir() or place.suffix == ".py"):
                    found[place.name] = place
        return found

    def renew_libraries(self):
        """Start Pyright again if other files define something else now. It reads them only once."""
        found = {}
        for path in self.folder.find_files(".py"):
            buffer = self.buffers.open_ones.get(path)
            try:
                module = reader.read(buffer.disk if buffer else self.folder.read(path))
            except (reader.Refused, OSError, UnicodeDecodeError):
                continue
            found[path] = [one[:3] for one in module.functions.values()], sorted(module.constants)
        was, self.importable = self.importable, found
        if was is not None and was != found and len({*was, *found}) > 1:
            server = self.services.language_server
            server.libraries = self.find_libraries()
            server.stop()
            server.pause.start()  # It begins again after this, with every open text.

    # Saying things ---------------------------------------------------------------------------

    def say(self, text, *, is_bad=False):
        self.drawing.say(text, is_bad=is_bad)

    def mark_files(self):
        """What stands next to the files: which have changes, and which GRUVE knows."""
        marks = self.dictating.make_marks()
        for path in self.buffers.find_changed():
            marks[path] = " ".join(filter(None, [marks.get(path), "●"]))
        return marks

    def show_graph(self):
        """Another graph, or another version of it, is on the canvas."""
        wiring, drawing, trying = self.wiring, self.drawing, self.trying
        has_graph = bool(wiring.graph)
        drawing.show_trail(wiring.trail)
        drawing.show_problem(wiring.problem.tell(wiring.file) if wiring.problem else "",
                             self.canvas.is_old and has_graph)
        drawing.stack.setCurrentWidget(self.canvas if has_graph else drawing.welcome)
        drawing.add_button.setVisible(has_graph and not wiring.is_plain)
        if not has_graph:
            self.show_welcome()
        self.dictating.show()
        trying.take_words()
        trying.check()
        trying.show()
        if not self.source.call.hasFocus():
            self.show_selected_line()
        title = " › ".join(filter(None, [wiring.file, *(stop.graph for stop in wiring.trail)]))
        self.setWindowTitle(f"{title} – Post-processors" if title else "Post-processors")

    def show_welcome(self):
        """Say why there is no graph, and offer the one thing that helps."""
        welcome, wiring = self.drawing.welcome, self.wiring
        if wiring.problem:
            welcome.show_text("This cannot be drawn yet", "Above you see which line is in the way, and why.")
        elif wiring.trail:
            welcome.show_text("There is no graph in this file", "A graph says which function gets which words.",
                              "New graph", lambda: self.filing.create_graph(wiring.file))
        else:
            welcome.show_text("Begin with a post-processor",
                              "It gets the words that you dictate, and pastes what you make of them.",
                              "New post-processor", lambda: self.filing.create("post-processor"))

    # Going somewhere ------------------------------------------------------------------------

    def open_first(self, file):
        """Open what was asked for, or else what was open last."""
        last, home = self.memory.get("file"), self.folder.home
        place = file.absolute() if file and file.is_file() else self.folder.place(file or last or "")
        is_there = place.is_file() and place.is_relative_to(home)
        if is_there:
            self.open_file(place.relative_to(home).as_posix(), "" if file else self.memory.get("graph") or "")
        if not self.wiring.trail:
            self.fill_canvas()
        if file and not is_there:
            self.say(f"{file} is not in {home}.", is_bad=True)

    def fill_canvas(self):
        """There is no graph on the canvas. Take the post-processor that was changed last, if there is any."""
        path = self.folder.find_newest()
        if not path:
            self.show_graph()
        elif self.source.buffer:  # That is what somebody is looking at.
            self.wiring.open(path, "process")
        else:
            self.open_file(path)

    def open_file(self, path, function="", *, focuses=False):
        """Show a file, and its graph if it has one."""
        self.say("")
        kind, module, line, last = self.folder.describe(path).kind, None, 1, None
        if path.endswith(".py"):
            try:
                module = self.folder.read_module(path)
            except reader.Refused as problem:
                line = problem.line
                self.say(problem.tell(), is_bad=True)
                module = self.folder.last_good.get(path)
            except (OSError, UnicodeDecodeError) as error:
                self.say(f"{path} cannot be read: {error}.", is_bad=True)
                return
        elif kind == "other":
            self.say(f"{path} is not a text.", is_bad=True)
            return
        known = module.functions if module else {}
        target = function if function in known else find_main(module) if module else \
            "process" if kind == "post-processor" else ""
        found = known.get(target)
        if found:
            line, last = found.line, found.end_line
        has_graph = target == "process" or found and found.kind == "graph"
        if has_graph and (path, target) != (self.wiring.file, self.wiring.name):
            self.wiring.open(path, target)
        self.show_source(path, line, last, focuses=focuses)
        shown = self.find_function_at(path, line)
        self.select_users(path, shown.name if shown else "")

    def open_place(self, path, line):
        """Go to a line of a file, and show the graph that it is in."""
        place = self.folder.place(path)
        if not place.is_file():
            self.say(f"There is no {path}.", is_bad=True)
            return
        if Path(path).is_absolute():
            self.show_source(Path(path), line)
            return
        self.show_source(path, line, focuses=True)
        self.follow_cursor(line)

    def choose_row(self, row, *, focuses=False):
        """A row of the files was clicked."""
        if row.kind != "folder":
            self.open_file(row.path, row.function, focuses=focuses)

    def choose_node(self, id):
        """The row of a node under the bench was clicked."""
        if self.canvas.graph and id in self.canvas.graph.nodes:
            self.canvas.reveal(id)
            self.canvas.choose([id])

    def show_library(self, function):
        self.selected_before = self.canvas.selection
        found = next(one for one in self.library.functions if one.name == function)
        self.show_source(LIBRARY_FILE, found.line, found.end_line)
        self.select_users(LIBRARY_FILE, function)

    def go_back(self, count):
        """Leave some of the graphs that were entered."""
        if count:
            self.wiring.leave(count)
        self.canvas.choose([])
        function = self.wiring.module and self.wiring.module.functions.get(self.wiring.name)
        if function:
            self.show_source(self.wiring.file, function.line, function.end_line)

    def open_node(self, id):
        """A node was double-clicked: into a graph, and to the code of anything else."""
        if not self.wiring.enter(id):
            self.go_to_code(id)

    def go_to_code(self, id):
        self.canvas.choose([id])
        if self.source.buffer:
            self.source.editor.setFocus()

    def go_to_problem(self):
        problem = self.wiring.problem
        if problem and problem.line:
            self.show_source(problem.file or self.wiring.file, problem.line, focuses=True)

    def go_to_body(self, path, function):
        """Go to the first line of a function's body, to write it."""
        self.reread()
        found = self.folder.read_module(path).functions.get(function)
        if found:
            self.show_source(path, min(found.line + 1, found.end_line), found.end_line, column=4, focuses=True)

    def show_source(self, path, line, last=None, *, column=0, focuses=False):
        """Show a file in the source pane. `path` is a Path for one that is not in the folder."""
        try:
            buffer = self.buffers.open(path)
        except (OSError, ValueError) as error:
            self.say(f"{path} cannot be shown: {error}.", is_bad=True)
            return
        title = path if isinstance(path, str) else "The library, gruve.nodes" if path == LIBRARY_FILE else path.name
        self.source.show_buffer(buffer, title)
        self.source.go_to(line, last, column, focuses=focuses)
        self.show_warning()
        self.buffers.tidy({path, self.wiring.file})
        self.counting.start()
        self.mark_tree(line)

    def mark_tree(self, line):
        """Mark the row of what the source shows."""
        path = self.source.buffer.path
        function = self.find_function_at(path, line)
        self.tree.select(Row("function", path, function.name) if function else Row("file", path))

    def find_function_at(self, path, line):
        if not isinstance(path, str) or not path.endswith(".py"):
            return None
        module = self.folder.last_good.get(path)
        return module and next((one for one in module.functions.values()
                                if module.lines.find_line(one.start) <= line <= one.end_line), None)

    def leave_line(self):
        self.say("")
        self.canvas.setFocus()

    def leave_source(self):
        """:q in the source, which is the way back to the canvas."""
        self.canvas.setFocus()

    # The selection ----------------------------------------------------------------------------

    def follow_selection(self):
        """Show the code of the node that was selected on the canvas."""
        canvas, wiring = self.canvas, self.wiring
        id = canvas.selection[-1] if canvas.selection else canvas.chosen_line[0] if canvas.chosen_line else None
        self.bench.mark(id)
        self.source.show_line(wiring.find_line(id) if id else None)
        if not id:
            return
        node = wiring.graph.nodes[id]
        found, statement = wiring.find_function(node), wiring.find_statement(id)
        if found and found.path is not None:
            self.show_source(found.path, found.function.line, found.function.end_line)
        elif statement:
            self.show_source(wiring.file, statement.line, statement.end_line)
        else:
            self.show_source(wiring.file, wiring.graph.function.line)

    def select_users(self, path, function):
        """Select what calls a function, without going there."""
        ids = self.wiring.find_users_of(path, function)
        self.canvas.select(ids)
        self.show_selected_line()

    def show_selected_line(self):
        id = self.canvas.selection[-1] if self.canvas.selection else None
        self.source.show_line(self.wiring.find_line(id) if id else None)
        self.bench.mark(id)

    def follow_cursor(self, line):
        """Somebody moved the cursor in the source. Select the node that belongs to it, in the graph that it is in."""
        path, wiring = self.source.buffer.path, self.wiring
        function = self.find_function_at(path, line)
        self.mark_tree(line)
        if not function:
            return
        here = path, function.name
        if function.kind == "graph" and here != (wiring.file, wiring.name):
            before = [index for index, stop in enumerate(wiring.trail) if (stop.file, stop.graph) == here]
            users = wiring.find_users_of(*here)
            if before:
                wiring.leave(len(wiring.trail) - 1 - before[-1])
            elif not (users and wiring.enter(users[0])):
                wiring.open(*here)
        if here == (wiring.file, wiring.name):
            id = wiring.find_node_at(line)
            self.canvas.select([id] if id else [])
            self.show_selected_line()
        else:
            self.select_users(*here)
        self.counting.start()

    def count_uses(self):
        """Say in how many places the function is used that the source shows."""
        buffer = self.source.buffer
        if not buffer or not buffer.is_ours or not buffer.path.endswith(".py"):
            self.source.show_uses(0)
            return
        function = self.find_function_at(buffer.path, buffer.editor.surface.find_caret_place()[0] + 1)
        self.uses = self.folder.find_uses(buffer.path, function.name) if function else []
        self.source.show_uses(len(self.uses))

    def show_uses(self, at):
        menu = menus.Menu(self)
        for title, work in menus.make_uses_rows(self, self.uses):
            menu.add(title, work)
        menu.popup(at)

    # Changing the graph --------------------------------------------------------------------------

    def list_choices(self):
        return list_choices(self.folder, self.wiring.file, self.wiring.name)

    def ask_node(self, spot=None, at=None):
        """Open the quick add. Without a Spot, the new node goes behind the selected one."""
        graph, canvas = self.wiring.graph, self.canvas
        if not graph:
            self.say("There is no graph to add to.", is_bad=True)
            return
        if self.wiring.is_plain:
            self.wiring.refuse_plain()
            return
        spot = spot or self.find_spot()
        if at is None:
            id = spot.source and spot.source[0]
            if id:
                canvas.reveal(id)
            at = canvas.mapToGlobal(canvas.to_view(canvas.places[id]).toPoint() + QPoint(60, 40) if id
                                    else QPoint(canvas.width() // 2 - 180, 60))
        wire = graph.find_wire(*spot.source) or graph.nodes[spot.source[0]].title if spot.source else ""
        note = f"Put a node between {wire} and {graph.nodes[spot.target[0]].title}" if spot.source and spot.target \
            else f"Add a node behind {wire}" if wire else f"Add a node for {'.'.join(spot.target)}" if spot.target \
            else "Add a node"
        self.quick_add.open(spot, at, self.list_choices(), self.wiring.module, graph,
                            graph.find_wire(*spot.source) if spot.source else "", note)
        canvas.hold(spot)

    def ask_function(self, spot):
        """Ask for the name of a new function, and use it at once."""
        def check(typed):
            if not is_name(typed.strip()):
                raise CannotEdit("Use letters, digits and _, and start with a letter.")
            if typed.strip() in self.wiring.module.functions:
                raise CannotEdit(f"There already is a function `{typed.strip()}` in this file.")
        self.filing.ask("New function", f"It is written into {self.wiring.file}, and becomes a node here.",
                        field="Name", value="tidy", check=check,
                        buttons=[("Create", lambda typed: self.add_choice(Choice("new", name=typed), spot), "primary"),
                                 ("Cancel", None, "")])

    def add_choice(self, choice, spot):
        def follow():
            if choice.kind == "new":  # It wants to be written next.
                self.go_to_body(self.wiring.file, choice.name)
            else:
                self.canvas.setFocus()
        self.wiring.add(choice, spot, follow)

    def add_function(self, path, function, spot=None):
        """Add a function that was dragged from a list, or chosen there."""
        if not self.wiring.graph:
            self.say("Open a post-processor first. Then this can go into its graph.", is_bad=True)
            return
        if self.is_on_canvas(path, function):
            self.say(f"`{function}` is the graph that is open. It cannot go into itself.", is_bad=True)
            return
        try:
            choice = make_choice(self.folder, path, function, self.wiring.file)
        except (reader.Refused, OSError, KeyError) as problem:
            self.say(f"{path} cannot be used right now: {problem}", is_bad=True)
            return
        self.wiring.add(choice, spot or self.find_spot())

    def add_from_library(self, function):
        """A double-click. Its first click selected something else already, but what counts is what was selected."""
        self.canvas.select(self.selected_before)
        self.add_function(str(LIBRARY_FILE), function)

    def find_spot(self):
        """Where a node goes if nobody says where: behind the selected one."""
        chosen = self.canvas.selection[-1] if self.canvas.selection else None
        if chosen is None or not self.canvas.cards[chosen].outs:
            return Spot(None)
        return Spot(None, (chosen, 0 if self.wiring.graph.nodes[chosen].unpacks else None))

    def is_on_canvas(self, path, function):
        return (path, function) == (self.wiring.file, self.wiring.name)

    def delete_selected(self):
        if self.canvas.selection:
            self.wiring.delete(self.canvas.selection)
        elif self.canvas.chosen_line:
            self.wiring.disconnect(*self.canvas.chosen_line)

    def duplicate_selected(self):
        if self.canvas.selection:
            id = self.canvas.selection[-1]
            self.wiring.edit(lambda sketch: sketch.duplicate(id))

    def rename_selected(self):
        if self.canvas.selection and self.canvas.cards[self.canvas.selection[-1]].outs:
            self.rename_wire(self.canvas.selection[-1], 0)

    def rename_wire(self, id, slot):
        node = self.wiring.graph.nodes[id]
        old = node.names[slot] if node.names else ""

        def check(typed):
            if not is_name(typed.strip()):
                raise CannotEdit("Use letters, digits and _, and start with a letter.")
        self.filing.ask(f"Rename the wire {old}" if old else "Name this wire", field="Name", value=old, check=check,
                        buttons=[("Rename", lambda new: self.wiring.edit(lambda sketch: sketch.rename(id, slot, new)),
                                  "primary"), ("Cancel", None, "")])

    def rewrite_line(self, line):
        """The line above the source was changed."""
        id = self.canvas.selection[-1] if self.canvas.selection else None
        if id is None:
            return
        self.wiring.edit(lambda sketch: sketch.rewrite(id, line), refuse=self.source.refuse_line)

    def undo(self):
        self.step_back("undo")

    def redo(self):
        self.step_back("redo")

    def step_back(self, which):
        """Undo or redo in the text that the canvas shows."""
        if self.wiring.file:
            buffer = self.buffers.open(self.wiring.file)
            buffer.move(getattr(buffer.editor, which))
            buffer.editor.read(lambda _: self.reread())

    # Menus ---------------------------------------------------------------------------------------

    def show_new_menu(self):
        menus.make_new_menu(self).popup(self.new_button.mapToGlobal(QPoint(0, self.new_button.height() + 2)))

    def show_canvas_menu(self, kind, what, at):
        make = {"blank": menus.make_blank_menu, "node": menus.make_node_menu, "wire": menus.make_wire_menu}[kind]
        if kind == "blank" and self.wiring.is_plain:
            return
        make(self, what, at).popup(at)

    # Texts that change ------------------------------------------------------------------------------

    def note_change(self, path):
        self.soon.start()

    def list_files(self):
        """Show the files as they are now, and what is in them."""
        self.dictating.look()
        self.tree.fill(self.folder.scan(), self.mark_files())
        self.renew_libraries()

    def reread(self):
        """Draw everything again from the texts as they are now."""
        self.soon.stop()
        self.list_files()
        if self.wiring.trail:
            self.wiring.refresh()
        else:
            self.fill_canvas()
        self.source.show_note()
        self.counting.start()

    def note_conflict(self, path):
        buffer = self.buffers.open_ones[path]
        self.conflicts[path] = f"{path} was deleted outside of this window. Saving writes it again." if buffer.is_gone \
            else f"{path} was changed outside of this window, and you have changes that are not saved."
        self.show_warning()
        self.soon.start()

    def show_warning(self):
        buffer = self.source.buffer
        said = self.conflicts.get(buffer.path, "") if buffer else ""
        self.source.show_warning(said, can_load=bool(buffer) and not buffer.is_gone)

    def load_from_disk(self):
        path = self.source.buffer.path
        self.conflicts.pop(path, None)
        self.buffers.load(path)
        self.show_warning()

    def keep_ours(self):
        path = self.source.buffer.path
        self.conflicts.pop(path, None)
        self.buffers.keep(path)
        self.show_warning()

    def save(self, paths=None, then=None):
        """Write every file that has changes, or these. `then(ok)` comes after the last one."""
        wanted = [path for path in paths or self.buffers.find_changed() if isinstance(path, str)]

        def finish(is_good):
            for path in wanted:
                self.conflicts.pop(path, None)
            self.show_warning()
            self.reread()
            if is_good:
                self.say_saved(wanted)
            if then:
                then(is_good)
        self.buffers.save(wanted, finish)

    def say_saved(self, paths):
        """Say what was saved, and what is wrong with it."""
        said = f"Saved {', '.join(paths)}" if paths else "There is nothing to save"
        for path in paths:
            problem = self.folder.describe(path).problem
            if problem:
                self.say(f"{said}, with a problem{f' in {path}' if len(paths) > 1 else ''}. {problem}", is_bad=True)
                return
        self.say(f"{said}.")

    def follow_moves(self, move):
        """Files have other paths now. `move` gives the new one, or None."""
        self.wiring.follow_moves(move)
        self.trying.follow_moves(move)
        self.memory.follow_moves(move)
        self.filing.try_to(self.dictating.dictation.follow_moves, move)
        buffer = self.source.buffer
        if buffer:
            self.source.title.setText(buffer.path if buffer.is_ours else self.source.title.text())

    def forget(self, paths):
        """These files are being deleted."""
        if any(stop.file in paths for stop in self.wiring.trail):
            self.trying.clear()
            self.wiring.close()

    # What others can see -----------------------------------------------------------------------------

    def describe(self):
        """The state of the window and the things in it, for the UI map."""
        wiring, problem, tree, table = self.wiring, self.wiring.problem, self.tree, self.bench.table
        state = {"file": wiring.file, "graph": wiring.name, "selection": self.canvas.selection,
                 "dirty": self.buffers.find_changed(), "status": self.drawing.said,
                 "problem": problem.tell(wiring.file) if problem else None,
                 "source": str(self.source.buffer.path) if self.source.buffer else None,
                 "running": self.trying.runner.is_running}
        things = []
        for item in tree.each():
            row, rect = item.data(0, Qt.UserRole), tree.visualItemRect(item)
            title = f"{row.path}::{row.function}" if row.function else row.path
            things.append((tree.viewport(), {"kind": "tree", "name": title, "rect": rect, "text": item.text(1),
                                             "problem": item.data(0, PROBLEM)}))
        library = self.library.list
        for number in range(library.count()):
            item = library.item(number)
            things.append((library.viewport(), {"kind": "library", "name": item.data(Qt.UserRole),
                                                "rect": library.visualItemRect(item)}))
        things += [(self.canvas, thing) for thing in self.canvas.describe_items()]
        for number, (title, text) in enumerate(self.bench.rows):
            rect = table.visualItemRect(table.item(number, 0)).united(table.visualItemRect(table.item(number, 1)))
            things.append((table.viewport(), {"kind": "bench", "name": title, "text": text, "rect": rect}))
        choices = self.quick_add.list
        for number in range(choices.topLevelItemCount()):
            item = choices.topLevelItem(number)
            rect = choices.visualItemRect(item)
            things.append((choices.viewport(), {"kind": "menu", "name": item.text(0), "text": item.text(1),
                                                "enabled": True, "rect": QRectF(rect)}))
        return state, things

    # The end -----------------------------------------------------------------------------------------

    def closeEvent(self, event):
        changed = self.buffers.find_changed()
        if changed and not self.is_leaving:
            event.ignore()
            if not any(sheet.isVisible() for sheet in self.root.findChildren(Sheet)):
                self.ask_to_leave(changed)
            return
        self.trying.keep_words()
        last = self.wiring.trail[0] if self.wiring.trail else None
        self.memory.save(size=[self.width(), self.height()], font_size=self.buffers.font_size,
                         file=last and last.file, graph=last and last.graph,
                         **{title: splitter.sizes() for title, splitter in self.splitters.items()})
        self.trying.runner.stop()
        self.buffers.dispose()
        self.services.dispose()
        event.accept()

    def ask_to_leave(self, changed):
        def leave(is_good=True):
            self.is_leaving = is_good
            if is_good:
                self.close()
        self.filing.ask("Save your changes?", ", ".join(changed), buttons=[
            ("Save", lambda: self.buffers.save(done=leave), "primary"), ("Discard", leave, ""), ("Cancel", None, "")])


def start(options):
    """Open the window, and give the status to leave with."""
    options.home.mkdir(parents=True, exist_ok=True)
    app = QApplication(sys.argv[:1])
    app.setApplicationName("gruve-nodes")
    app.setDesktopFileName("gruve-nodes")
    app.setStyle("Fusion")
    app.setFont(font(13))
    now.folder = now.Folder(options.home)
    window = Window(options)
    if options.ui_map:
        from .uimap import UiMap
        window.ui_map = UiMap(window, options.ui_map.absolute(), window.describe)
    signal.signal(signal.SIGTERM, lambda *_: window.close())
    beat = QTimer(app, interval=500)  # Python sees a signal only when it gets to run.
    beat.timeout.connect(lambda: None)
    beat.start()
    window.show()
    return app.exec()
