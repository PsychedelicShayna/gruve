"""The graph on the canvas: read from the text after every change, and changed by editing that text.

Nothing about a graph is kept anywhere else. While the text cannot be drawn, the canvas keeps the last
graph that could, and says which line is in the way.
"""
import ast
from collections import namedtuple

from PySide6.QtCore import QObject, Signal

from gruve.nodes import reader
from gruve.nodes.check import Check
from gruve.nodes.ports import choose_port, find_ports
from gruve.nodes.writer import CannotEdit, Sketch, read_pins

from .cards import Look, Result
from .choices import explain, prepare

# A graph that somebody went into. `node` is the node of the graph before it that it was entered through.
Stop = namedtuple("Stop", "file graph node", defaults=("",))
KINDS = {"or": "choice", "list": "choice"}
HEAD = 16  # From the top of a node to the middle of its title.


def flatten(text):
    """Code of several lines on one, or None if that would lose something."""
    lines = text.splitlines()
    flat = " ".join(line.strip() for line in lines)
    try:
        same = ast.dump(ast.parse(flat.strip())) == ast.dump(ast.parse(text.strip()))
    except (SyntaxError, ValueError):
        return None
    return flat if len(lines) < 2 or same and "#" not in text else None


def draw_plain(function):
    """A graph with an ordinary function as its only node, for a post-processor that is just Python."""
    inputs = [one.name for one in function.parameters if one.kind in ("plain", "positional")]
    given = ", ".join(inputs)
    return reader.read(f"@graph\ndef {function.name}({given}):\n    return {function.name}({given})\n")


def find_setting_names(argument):
    """The names that an input mentions, if no wire ends there."""
    return () if argument.node is not None or argument.code is None else reader.find_free_names(argument.code)


class Wiring(QObject):
    shown = Signal()          # Another graph or another version of it is on the canvas.
    edited = Signal()         # Something was changed on the canvas.
    refused = Signal(str)     # Why something is not possible.
    join_wanted = Signal(object)   # A Drop onto an input that already has a wire.

    def __init__(self, folder, buffers, canvas):
        super().__init__(canvas)
        self.folder, self.buffers, self.canvas = folder, buffers, canvas
        self.trail = []      # The Stops from the graph that runs to the one on the canvas.
        self.module = None   # The file as it was when it could last be drawn.
        self.graph = None
        self.problem = None  # What is in the way: of drawing this text at all, or else of running it.
        self.is_plain = False  # It is a function without wires that we could change.

    @property
    def file(self):
        return self.trail[-1].file if self.trail else None

    @property
    def name(self):
        return self.trail[-1].graph if self.trail else None

    @property
    def prefix(self):
        """What the ids of these nodes begin with in the events of a run."""
        return "".join(f"{stop.node}/" for stop in self.trail[1:])

    # Going somewhere ------------------------------------------------------------------------

    def open(self, file, name):
        """Show a graph for itself, so that this is what runs."""
        self._go([Stop(file, name)])

    def enter(self, id):
        """Go into a node that is a graph itself. Whether it is one."""
        found = self.find_function(self.graph.nodes[id]) if self.graph and id in self.graph.nodes else None
        if not found or found.function.kind != "graph" or not isinstance(found.path, str):
            return False
        self._go([*self.trail, Stop(found.path, found.function.name, id)])
        return True

    def leave(self, count=1):
        """Go back to a graph before, and to the node through which somebody left it."""
        if count < len(self.trail):
            node = self.trail[-count].node
            self._go(self.trail[:-count])
            if node in self.canvas.cards:
                self.canvas.reveal(node)

    def _go(self, trail):
        self.trail, self.module, self.graph = trail, None, None
        self.canvas.clear()
        self.refresh()

    def close(self):
        self.trail, self.module, self.graph, self.problem = [], None, None, None
        self.canvas.clear()
        self.shown.emit()

    def follow_moves(self, move):
        """Files have other paths now. `move` gives the new one, or None."""
        self.trail = [stop._replace(file=move(stop.file) or stop.file) for stop in self.trail]

    def rename_function(self, file, old, new):
        self.trail = [stop._replace(graph=new) if (stop.file, stop.graph) == (file, old) else stop
                      for stop in self.trail]

    # Reading ------------------------------------------------------------------------------

    def refresh(self):
        """Draw the graph as the text has it now."""
        if not self.trail:
            return
        self.problem, check = None, Check(self.folder)
        try:
            module = self.folder.read_module(self.file)
        except reader.Refused as problem:
            self.problem = problem
        except (OSError, UnicodeDecodeError):
            self.problem = reader.Refused(0, "the file is gone.")
        else:
            self._draw(module, check)
        self.canvas.is_old = bool(self.problem)
        if not self.graph:
            self.canvas.clear()
        elif not self.problem:
            self.problem = check.find_stop(self.file) or \
                check.find_graph_problem(self.file, self.module, self.graph)
        self.canvas.update()
        self._check_trail()
        self.shown.emit()

    def _draw(self, module, check):
        name = self._find_name(module)
        graph = module.graphs.get(name)
        self.is_plain = name in module.functions and name not in module.graphs
        if isinstance(graph, reader.Refused):
            self.problem = graph
            return
        if name is None:
            self.module = self.graph = None
            return
        self.trail[-1] = self.trail[-1]._replace(graph=name)
        if self.is_plain:
            graph = draw_plain(module.functions[name]).graphs[name]
        self.module, self.graph = module, graph
        gaps = check.find_gaps(self.file, module, graph)
        looks = {id: self._make_look(node, gaps.get(id, "")) for id, node in graph.nodes.items()}
        self.canvas.show_graph(graph, looks, {} if self.is_plain else read_pins(module.text).get(name, {}))

    def _find_name(self, module):
        """The name of the graph by now. If somebody just renamed it in the text, we go along."""
        if self.name in module.functions:
            return self.name
        known = self.module.functions if self.module else {}
        fresh = [name for name in module.graphs if name not in known]
        if len(fresh) == 1 and known:
            return fresh[0]
        return find_main(module)

    def _check_trail(self):
        """Keep the way here only as far as the graphs before still lead here."""
        for index in range(len(self.trail) - 1, 0, -1):
            outer, inner = self.trail[index - 1], self.trail[index]
            try:
                module = self.folder.read_module(outer.file)
                graph = module.graphs[outer.graph]
                nodes = graph.nodes
            except (reader.Refused, OSError, UnicodeDecodeError, KeyError, AttributeError):
                continue  # It cannot be read right now, which says nothing about where it leads.
            leading = [node.id for node in nodes.values() if node.kind == "call" and self._leads(
                self.folder.find(outer.file, module, node.title), inner)]
            if not leading:
                self.trail = self.trail[index:]
                self.trail[0] = self.trail[0]._replace(node="")
                return
            if inner.node not in leading:
                self.trail[index] = inner._replace(node=leading[0])

    @staticmethod
    def _leads(found, stop):
        return bool(found) and (found.path, found.function.name) == (stop.file, stop.graph)

    def find_function(self, node):
        """Found for what a node calls, or None."""
        if node.kind != "call" or not self.module:
            return None
        if self.is_plain:
            return self.folder.find(self.file, self.module, self.name)
        return self.folder.find(self.file, self.module, node.title)

    def _make_look(self, node, problem):
        found = self.find_function(node)
        kind = KINDS.get(node.kind, node.kind)
        tip = ""
        if node.kind == "call":
            kind = {"class": "function"}.get(found.function.kind, found.function.kind) if found else "unknown"
            tip = explain(found.function) if found else "" if problem else f"Nothing is known about `{node.title}`."
        elif node.kind == "expression":
            tip = node.title
        elif node.kind == "or":
            tip = "The first one that brings something. The next one only starts if it is needed."
        missing = {one.name for one in self.graph.missing}
        ports = [port._replace(is_needed=port.is_needed or port.argument is not None and any(
                     name.id in missing for name in find_setting_names(node.arguments[port.argument])))
                 for port in find_ports(node, found and found.function)]
        return Look(kind, node.title, ports, tip, problem)

    def find_users_of(self, path, name):
        """The nodes on the canvas that call this function."""
        if not self.graph:
            return []
        return [node.id for node in self.graph.nodes.values() if node.kind == "call"
                and (found := self.find_function(node)) and (found.path, found.function.name) == (path, name)]

    def find_node_at(self, line):
        """The node of a line, from 1, of the text."""
        for statement in self.graph.statements if self.graph and not self.is_plain else ():
            if statement.line <= line <= statement.end_line:
                return statement.node
        return None

    def find_statement(self, id):
        node = self.graph.nodes.get(id) if self.graph else None
        return self.graph.statements[node.statement] if node and node.statement is not None else None

    def find_line(self, id):
        """The line of a node as somebody can edit it in one row, or None."""
        statement = None if self.is_plain else self.find_statement(id)
        return flatten(self.module.text[statement.start:statement.end]) if statement else None

    # Editing ------------------------------------------------------------------------------

    def edit(self, change, then=None, refuse=None):
        """Let `change(sketch)` edit the text, as one step to undo. What it selected is selected then."""
        if self.is_plain:
            self.refuse_plain()
            return
        file, made = self.file, []

        def work(text):
            sketch = Sketch(text, self.name, self._find_for_sketch)
            change(sketch)
            made.append(sketch.selected)
            return sketch.finish()

        def finish():
            self.edited.emit()
            if file == self.file:
                self.refresh()
                if made[0]:
                    self.canvas.select([made[0]])
                    self.canvas.selection_changed.emit()
            if then:
                then()
        self.buffers.edit(file, work, finish, refuse)

    def refuse_plain(self):
        self.refused.emit(f"`{self.name}` is an ordinary function. Only a function under `@graph` has wires.")

    def _find_for_sketch(self, module, title):
        found = self.folder.find(self.file, module, title)
        return found and found.function

    def add(self, choice, spot, then=None):
        """Add a node at a Spot of the canvas: anywhere, behind an output, before an input, or in a wire."""
        file = self.file

        def change(sketch):
            for end in filter(None, (spot.source, spot.target)):
                if end[0] not in sketch.graph.nodes:
                    raise CannotEdit("The graph has changed meanwhile. Please try again.")
            code, function = prepare(sketch, choice, file)
            if spot.source and spot.target:
                sketch.insert(*spot.target, code, function)
            elif spot.target:
                self._add_before(sketch, code, function, *spot.target)
            else:
                source, slot = spot.source or (None, None)
                sketch.add(code, function=function, source=source, slot=slot)
            if spot.place:
                sketch.pin({sketch.selected: find_corner(spot)})
        self.edit(change, then)

    @staticmethod
    def _add_before(sketch, code, function, target, port):
        sketch.hold("into", target)
        sketch.add(code, function=function, before=target)
        sketch.hold("made", sketch.selected)
        made = sketch.held_node("made")
        sketch.connect(made.id, 0 if made.unpacks else None, sketch.held_node("into").id, port)
        sketch.selected = sketch.held_node("made").id

    def connect(self, drop):
        """A wire was dropped on a node. If its input has one already, ask what should become of both."""
        node, ports = self.graph.nodes[drop.target], self.canvas.looks[drop.target].ports
        port = next((port for port in ports if port.name == drop.port), None) or choose_port(ports)
        if not port:
            taken = [port for port in ports if port.argument is not None and node.arguments[port.argument].node]
            if len(taken) != 1 or node.kind == "expression":
                self.refused.emit(f"Drop the wire on one of the inputs of `{node.title}`. All of them are taken."
                                  if node.kind != "expression" else
                                  "The wires of an expression are part of its text. Change its line instead.")
                return
            port = taken[0]
        drop = drop._replace(port=port.name)
        argument = node.arguments[port.argument] if port.argument is not None else None
        if argument and (argument.node, argument.slot) == (drop.source, drop.slot):
            return
        if argument and argument.node is not None and argument.kind != "mention":
            self.join_wanted.emit(drop)
        else:
            self.join(drop, "replace")

    def join(self, drop, how):
        """Let a wire end at an input. `how` says what becomes of a wire that is there already, as in Sketch.connect."""
        def change(sketch):
            if not drop.old:
                sketch.connect(drop.source, drop.slot, drop.target, drop.port, how)
                return
            sketch.hold("wire", drop.source), sketch.hold("end", drop.target)
            sketch.disconnect(*drop.old)
            sketch.connect(sketch.held_node("wire").id, drop.slot, sketch.held_node("end").id, drop.port, how)
        self.edit(change)

    def disconnect(self, id, port):
        self.edit(lambda sketch: sketch.disconnect(id, port))

    def delete(self, ids):
        def change(sketch):
            for id in ids:
                sketch.hold(("chosen", id), id)
            for id in ids:
                sketch.delete(sketch.held_node(("chosen", id)).id)
            sketch.selected = None
        self.edit(change)

    def move(self, places):
        """Nodes were dragged somewhere."""
        self.edit(lambda sketch: sketch.pin(places))

    def arrange(self):
        """Forget every place that was chosen by hand."""
        self.edit(lambda sketch: sketch.pinned.clear(), self.canvas.fit)

    # Results ------------------------------------------------------------------------------

    def show_results(self, events, *, is_stale=False):
        """Show what a run said about the nodes of this graph. `events` has the last one of each node."""
        results = {}
        if self.graph:
            for id in self.graph.nodes:
                event = events.get(self.prefix + id)
                if event:
                    text = event["value"] if event["state"] == "value" else event.get("why", "")
                    results[id] = Result(event["state"], text, event.get("parts"))
        self.canvas.show_results(results, is_stale=is_stale)


def find_main(module):
    """The graph or function of a file that is worth showing first."""
    if "process" in module.functions:
        return "process"
    return next(iter(module.graphs), None)


def find_corner(spot):
    """Where the corner of a new node goes, so that it is under the pointer, or that its port is."""
    x, y = spot.place
    if spot.source:
        return x, y - 2.6 * HEAD
    return (x - 130, y - HEAD) if spot.target else (x - 50, y - HEAD)
