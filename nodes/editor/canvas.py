"""The graph as nodes and wires. It shows what the source says, and tells the window what somebody wants.

Nothing changes here by itself: a dropped wire or a deleted node is a wish, which the window turns into an
edit of the text. The new text then comes back as a new graph. Only where a node is dragged to is decided
here, until it is let go.
"""
from collections import namedtuple
import json

from PySide6.QtCore import QEvent, QPoint, QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPainterPathStroker, QPen
from PySide6.QtWidgets import QToolTip, QWidget

from .cards import REACH, Card
from .layout import Item, Wire, arrange
from .look import GRID, GROUND, MINT, RED, SKY, name

# Where a new node is wanted: at a place of the canvas, behind an output (id, slot), in front of an input
# (id, port), or in the wire that ends at an input if both are given.
Spot = namedtuple("Spot", "place source target", defaults=(None, None, None))
# A wire that was let go over a node. `port` is None if it was not over one of its inputs. `old` is the input
# (id, port) that it was taken from.
Drop = namedtuple("Drop", "source slot target port old at")
# A wire on the canvas, by its output and its input.
Line = namedtuple("Line", "source slot target port path")

FUNCTION = "application/x-gruve-function"  # What is dragged here from the lists: {"path": …, "name": …}.
SMALLEST, LARGEST, EDGE = .3, 2, 28
READABLE = .62  # Below this a graph is shown in part rather than as a whole, unless somebody asks for all of it.


def make_path(points):
    """A soft line through places, level at both ends."""
    path = QPainterPath(points[0])
    for start, end in zip(points, points[1:]):
        reach = max(abs(end.x() - start.x()) / 2, 30 if end.x() < start.x() + 30 else 0)
        path.cubicTo(start + QPointF(reach, 0), end - QPointF(reach, 0), end)
    return path


class Canvas(QWidget):
    selection_changed = Signal()
    opened = Signal(str)                      # A node was double-clicked, or Enter was pressed on it.
    add_wanted = Signal(object, QPoint)       # Spot, and where on the screen.
    connect_wanted = Signal(object)           # Drop
    disconnect_wanted = Signal(str, str)      # A node and its input.
    menu_wanted = Signal(str, object, QPoint) # 'blank' with a Spot, 'node' with an id, or 'wire' with a Line.
    moved = Signal(object)                    # {id: (x, y)} of the nodes that were dragged.
    dropped = Signal(object, object)          # {"path", "name"} of a function, and its Spot.

    def __init__(self):
        super().__init__()
        name(self, "Canvas")
        self.setFocusPolicy(Qt.StrongFocus)
        self.setMouseTracking(True)
        self.setAcceptDrops(True)
        self.setMinimumSize(200, 140)
        self.graph, self.cards, self.places, self.lines = None, {}, {}, []
        self.looks, self.pins, self.results = {}, {}, {}
        self.selection, self.chosen_line = [], None  # Ids in the order they were chosen, or one (id, port).
        self.scale, self.origin = 1.0, QPointF(EDGE, EDGE)
        self.follows = True        # The view follows the graph until somebody moves it.
        self.is_whole = False      # Somebody asked to see everything, however small.
        self.is_old = False        # The source cannot be drawn right now, so this is from before.
        self.is_stale = False      # The results are from before the last change.
        self.pressed = None        # What the mouse button went down on, until it is let go.
        self.pull = None           # A wire that is being dragged: its fixed end and the free one.
        self.hovered = None

    # What is shown -------------------------------------------------------------------------

    def show_graph(self, graph, looks, pins):
        """Draw a graph. `looks` has a Look for every node, and `pins` the places that were chosen by hand."""
        self.graph, self.looks, self.pins = graph, looks, pins
        self.selection = [id for id in self.selection if id in graph.nodes]
        self.chosen_line = None
        self.pull = None
        self.rebuild()

    def clear(self):
        self.graph, self.cards, self.places, self.lines, self.selection = None, {}, {}, [], []
        self.chosen_line = self.pull = None
        self.update()

    def show_results(self, results, *, is_stale=False):
        """What the last run gave, as {id: Result}."""
        self.results, self.is_stale = results, is_stale
        if self.graph:
            self.rebuild()

    def rebuild(self):
        nodes, saw_all = self.graph.nodes, self.shows_all()
        self.cards = {}
        for id, node in nodes.items():
            sources = [one.node and (self.graph.find_wire(one.node, one.slot) or nodes[one.node].title)
                       for one in node.arguments]
            self.cards[id] = Card(node, self.looks[id], self.results.get(id), sources)
        items = [Item(id, card.width, card.height, [point.y() for point in card.ins.values()],
                      [point.y() for point in card.outs.values()], self.pins.get(id), nodes[id].kind == "input")
                 for id, card in self.cards.items()]
        ends, wires = [], []
        for id, card in self.cards.items():
            for number, port in enumerate(card.look.ports):
                argument = nodes[id].arguments[port.argument] if port.argument is not None else None
                if argument and argument.node is not None:
                    outs = [*self.cards[argument.node].outs]
                    slot = argument.slot if argument.slot in outs else outs[0]
                    ends.append((argument.node, slot, id, port.name))
                    wires.append(Wire(argument.node, outs.index(slot), id, number))
        places, self.routes = arrange(items, wires)
        self.places = {id: QPointF(*place) for id, place in places.items()}
        self.ends = ends
        self.draw_lines()
        if self.follows:
            self.fit(SMALLEST if self.is_whole else READABLE)
        elif saw_all and not self.shows_all():  # Something moved out of view that nobody pushed there.
            self.bring_back()
        self.setAccessibleDescription(", ".join(f"{id}: {node.title}" for id, node in nodes.items()))
        self.update()

    def draw_lines(self):
        """Lay every wire between its two ends."""
        self.lines = []
        for number, (source, slot, target, port) in enumerate(self.ends):
            start = self.places[source] + self.cards[source].outs[slot]
            end = self.places[target] + self.cards[target].ins[port]
            between = [QPointF(x, y) for x, y in self.routes.get(number, ())]
            self.lines.append(Line(source, slot, target, port, make_path([start, *between, end])))

    def select(self, ids):
        """Choose nodes without telling anybody, because the window already knows."""
        self.selection = [id for id in ids if self.graph and id in self.graph.nodes]
        self.chosen_line = None
        if self.selection:
            self.reveal(self.selection[-1])
        self.update()

    def choose(self, ids):
        """Choose nodes because the person did.

        That tells the window even if they were chosen already, because it may show something else by now.
        """
        self.selection, self.chosen_line = ids, None
        self.update()
        self.selection_changed.emit()

    # The view ------------------------------------------------------------------------------

    def find_bounds(self):
        rect = QRectF()
        for id, card in self.cards.items():
            rect = rect.united(QRectF(self.places[id].x(), self.places[id].y(), card.width, card.height))
        return rect

    def shows_all(self):
        rect = self.find_bounds()
        return QRectF(self.rect()).contains(QRectF(self.to_view(rect.topLeft()), rect.size() * self.scale))

    def bring_back(self):
        """Move the view as little as needed to show everything again, or fit it if that is not enough."""
        rect = self.find_bounds()
        start, size = self.to_view(rect.topLeft()), rect.size() * self.scale
        room = self.width() - 2 * EDGE - size.width(), self.height() - 2 * EDGE - size.height()
        if min(room) < 0:
            self.fit(READABLE)
        else:
            place = QPointF(min(max(start.x(), EDGE), EDGE + room[0]), min(max(start.y(), EDGE), EDGE + room[1]))
            self.origin += place - start

    def fit(self, smallest=SMALLEST):
        """Bring everything into view, or as much as fits when it is drawn no smaller than this."""
        rect = self.find_bounds()
        if rect.isEmpty() or self.width() < 60 or self.height() < 60:
            return
        room = min((self.width() - 2 * EDGE) / rect.width(), (self.height() - 2 * EDGE) / rect.height())
        self.scale = min(max(room, smallest), 1.0)
        self.origin = QPointF(self.width() / 2, self.height() / 2) - rect.center() * self.scale
        if room < smallest:  # The beginning of a graph says most about it, and the selected node even more.
            start = rect.topLeft() * self.scale
            self.origin = QPointF(max(self.origin.x(), EDGE - start.x()), max(self.origin.y(), EDGE - start.y()))
            if self.selection:
                self.reveal(self.selection[-1])
        self.update()

    def show_all(self):
        """Bring everything into view, however small that makes it."""
        self.follows = self.is_whole = True
        self.fit()

    def reveal(self, id):
        """Move the view as little as needed to show a node."""
        place, card = self.to_view(self.places[id]), self.cards[id]
        width, height = card.width * self.scale, card.height * self.scale
        x = min(max(place.x(), 20), max(self.width() - width - 20, 20))
        y = min(max(place.y(), 20), max(self.height() - height - 20, 20))
        self.origin += QPointF(x - place.x(), y - place.y())

    def to_view(self, point):
        return point * self.scale + self.origin

    def to_scene(self, point):
        return (QPointF(point) - self.origin) / self.scale

    def zoom(self, factor, middle):
        scale = min(max(self.scale * factor, SMALLEST), LARGEST)
        fixed = self.to_scene(middle)
        self.scale, self.follows, self.is_whole = scale, False, False
        self.origin = QPointF(middle) - fixed * scale
        self.update()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        if self.follows and self.graph:
            self.fit(SMALLEST if self.is_whole else READABLE)

    def hold(self, spot=None):
        """Keep showing a wire that was pulled to a free place, until the node for it is chosen. Or let go of it."""
        self.pull, end = None, spot and spot.place and (spot.source or spot.target)
        if end:
            card = self.cards[end[0]]
            self.pull = {"source": spot.source, "target": spot.target, "free": QPointF(*spot.place),
                         "fixed": self.places[end[0]] + (card.outs if spot.source else card.ins)[end[1]]}
        self.update()

    # What is where --------------------------------------------------------------------------

    def find(self, point):
        """What is at a place of the widget.

        That is ('in', id, port), ('out', id, slot), ('node', id), ('wire', Line), or None.
        """
        scene, reach = self.to_scene(point), REACH / min(self.scale, 1)
        for id in reversed(self.cards):
            local = scene - self.places[id]
            for kind, ends in ("in", self.cards[id].ins), ("out", self.cards[id].outs):
                near = [(abs(local.x() - end.x()) + abs(local.y() - end.y()), key) for key, end in ends.items()
                        if abs(local.x() - end.x()) <= reach and abs(local.y() - end.y()) <= min(reach, 10.5)]
                if near:
                    return kind, id, min(near, key=lambda one: one[0])[1]
        for id in reversed(self.cards):
            card, local = self.cards[id], scene - self.places[id]
            if 0 <= local.x() <= card.width and 0 <= local.y() <= card.height:
                return "node", id
        stroker = QPainterPathStroker()
        stroker.setWidth(12 / self.scale)
        for line in reversed(self.lines):
            if stroker.createStroke(line.path).contains(scene):
                return "wire", line
        return None

    def find_middle(self, line):
        """A place on a wire where nothing else is in front of it, close to its middle."""
        for percent in (.5, .42, .58, .34, .66, .26, .74, .18, .82, .1, .9):
            point = self.to_view(line.path.pointAtPercent(percent))
            found = self.find(point)
            if found and found[0] == "wire" and found[1][:4] == line[:4]:
                return point
        return None

    # Drawing ------------------------------------------------------------------------------

    def paintEvent(self, event):
        painter = QPainter(self)
        painter.setRenderHint(QPainter.Antialiasing)
        painter.fillRect(self.rect(), QColor(GROUND))
        self._draw_grid(painter)
        if not self.graph:
            return
        painter.translate(self.origin)
        painter.scale(self.scale, self.scale)
        painter.setOpacity(.42 if self.is_old else 1)
        for line in self.lines:
            self._draw_wire(painter, line)
        wired, taken = {}, {}
        for line in self.lines:
            wired.setdefault(line.target, set()).add(line.port)
            taken.setdefault(line.source, set()).add(line.slot)
        for id, card in self.cards.items():
            painter.save()
            painter.translate(self.places[id])
            card.draw(painter, is_selected=id in self.selection, is_hovered=self.hovered == id,
                      wired=wired.get(id, ()), taken=taken.get(id, ()), result_opacity=.45 if self.is_stale else 1)
            painter.restore()
        if self.pull:
            self._draw_pull(painter)

    def _draw_grid(self, painter):
        step = 26 * self.scale
        while step < 16:
            step *= 2
        painter.setPen(QPen(QColor(GRID), 1.6))
        x = self.origin.x() % step
        while x < self.width():
            y = self.origin.y() % step
            while y < self.height():
                painter.drawPoint(QPointF(x, y))
                y += step
            x += step

    def _draw_wire(self, painter, line):
        result = None if self.is_stale else self.results.get(line.source)
        state = result.state if result else ""
        if state == "value" and result.parts and result.parts.get(self.graph.find_wire(line.source, line.slot)) is None:
            state = "nothing"
        is_chosen = self.chosen_line == (line.target, line.port)
        is_near = is_chosen or line.source in self.selection or line.target in self.selection
        color = QColor(MINT if is_chosen else RED if state == "failed" else SKY)
        color.setAlphaF(1 if is_near else .62)
        pen = QPen(color, 3 if is_chosen else 2, Qt.SolidLine, Qt.RoundCap)
        if state in ("nothing", "cancelled", "idle"):  # No words went this way.
            pen.setDashPattern([1, 3])
        pulled = self.pull and self.pull.get("old") == (line.target, line.port)
        if not pulled:
            painter.setPen(pen)
            painter.setBrush(Qt.NoBrush)
            painter.drawPath(line.path)

    def _draw_pull(self, painter):
        start, end = self.pull["fixed"], self.pull["free"]
        points = [start, end] if self.pull["source"] else [end, start]
        painter.setPen(QPen(QColor(MINT), 2.4, Qt.SolidLine, Qt.RoundCap))
        painter.setBrush(Qt.NoBrush)
        painter.drawPath(make_path(points))
        painter.setBrush(QColor(MINT))
        painter.drawEllipse(end, 4, 4)
        over = self.pull.get("over")
        if over:
            card = self.cards[over]
            painter.setBrush(Qt.NoBrush)
            painter.drawRoundedRect(QRectF(self.places[over].x() - 4, self.places[over].y() - 4,
                                           card.width + 8, card.height + 8), 11, 11)

    # The mouse -----------------------------------------------------------------------------

    def mousePressEvent(self, event):
        point, found = event.position(), self.find(event.position())
        self.setFocus()
        if event.button() == Qt.MiddleButton:
            self.pressed = {"kind": "pan", "at": point, "moved": False}
        elif event.button() == Qt.LeftButton:
            self._press(found, point, event.modifiers())

    def _press(self, found, point, modifiers):
        kind = found[0] if found else "pan"
        self.pressed = {"kind": kind, "at": point, "moved": False}
        if kind in ("in", "out"):
            self._start_pull(*found, point)
        elif kind == "node":
            id = found[1]
            is_chosen, adds = id in self.selection, modifiers & (Qt.ControlModifier | Qt.ShiftModifier)
            if adds:
                rest = [one for one in self.selection if one != id]
                self.choose(rest if is_chosen else [*rest, id])
            elif not is_chosen:
                self.choose([id])
            # With one that is chosen already, all of them can be dragged. Only without that it was a click.
            self.pressed |= {"id": id, "may_drag": is_chosen and not adds,
                             "from": {one: QPointF(self.places[one]) for one in self.selection}}
        elif kind == "wire":
            self.selection, self.chosen_line = [], (found[1].target, found[1].port)
            self.selection_changed.emit()
            self.update()
        elif not modifiers & (Qt.ControlModifier | Qt.ShiftModifier):
            self.choose([])

    def _start_pull(self, kind, id, end, point):
        """Take a wire at one of its ends. An input that has one lets go of it."""
        card, place = self.cards[id], self.places[id]
        self.pull = {"free": self.to_scene(point), "over": None}
        if kind == "out":
            self.pull |= {"source": (id, end), "target": None, "fixed": place + card.outs[end]}
            return
        line = next((line for line in self.lines if (line.target, line.port) == (id, end)), None)
        if line:
            start = self.places[line.source] + self.cards[line.source].outs[line.slot]
            self.pull |= {"source": (line.source, line.slot), "target": None, "old": (id, end), "fixed": start}
        else:
            self.pull |= {"source": None, "target": (id, end), "fixed": place + card.ins[end]}

    def mouseMoveEvent(self, event):
        point = event.position()
        if not self.pressed:
            found = self.find(point)
            hovered = found[1] if found and found[0] == "node" else None
            self.setCursor(Qt.CrossCursor if found and found[0] in ("in", "out")
                           else Qt.PointingHandCursor if found and found[0] == "wire" else Qt.ArrowCursor)
            if hovered != self.hovered:
                self.hovered = hovered
                self.update()
            return
        step = point - self.pressed["at"]
        if not self.pressed["moved"] and step.manhattanLength() < 5:
            return
        if not self.pressed["moved"]:
            self.pressed |= {"moved": True, "origin": QPointF(self.origin)}
        if self.pull:
            found = self.find(point)
            over = found[1] if found and found[0] in ("node", "in", "out") else None
            fixed = (self.pull["source"] or self.pull["target"])[0]
            self.pull |= {"free": self.to_scene(point), "over": over if over != fixed else None}
        elif self.pressed["kind"] == "node":
            for id, start in self.pressed["from"].items():
                self.places[id] = start + step / self.scale
            self.routes = {number: () if {source, target} & self.pressed["from"].keys() else self.routes.get(number, ())
                           for number, (source, _, target, _) in enumerate(self.ends)}
            self.draw_lines()
        elif self.pressed["kind"] == "pan":
            self.follows = False
            self.origin = self.pressed["origin"] + step
        self.update()

    def mouseReleaseEvent(self, event):
        pressed, self.pressed = self.pressed, None
        pull, self.pull = self.pull, None
        if not pressed:
            return
        if pull and pressed["moved"]:
            self._drop_pull(pull, event.position(), event.globalPosition().toPoint())
        elif pressed["kind"] == "node" and pressed["moved"]:
            self.follows = False
            self.moved.emit({id: (self.places[id].x(), self.places[id].y()) for id in pressed["from"]})
        elif pressed["kind"] == "node" and pressed["may_drag"]:
            self.choose([pressed["id"]])
        self.update()

    def _drop_pull(self, pull, point, at):
        found = self.find(point)
        kind, id = (found[0], found[1]) if found and found[0] != "wire" else (None, None)
        old = pull.get("old")
        if pull["source"]:
            source, slot = pull["source"]
            if id is None:
                if old:
                    self.disconnect_wanted.emit(*old)
                else:
                    scene = self.to_scene(point)
                    self.add_wanted.emit(Spot((scene.x(), scene.y()), pull["source"]), at)
            elif kind == "in" and (id, found[2]) != old:
                self.connect_wanted.emit(Drop(source, slot, id, found[2], old, at))
            elif kind != "in" and id != source and (not old or id != old[0]):
                self.connect_wanted.emit(Drop(source, slot, id, None, old, at))
            return
        target, port = pull["target"]
        if id is None:
            scene = self.to_scene(point)
            self.add_wanted.emit(Spot((scene.x(), scene.y()), None, pull["target"]), at)
        elif id != target and self.cards[id].outs:
            slot = found[2] if kind == "out" else next(iter(self.cards[id].outs))
            self.connect_wanted.emit(Drop(id, slot, target, port, None, at))

    def mouseDoubleClickEvent(self, event):
        if event.button() != Qt.LeftButton:
            return
        found = self.find(event.position())
        self.pressed = self.pull = None
        if not found:
            self.add_wanted.emit(self.make_spot(event.position()), event.globalPosition().toPoint())
        elif found[0] == "wire":
            self.add_wanted.emit(self.make_line_spot(found[1]), event.globalPosition().toPoint())
        elif found[0] == "node":
            self.opened.emit(found[1])

    def make_spot(self, point):
        scene = self.to_scene(point)
        return Spot((scene.x(), scene.y()))

    @staticmethod
    def make_line_spot(line):
        return Spot(None, (line.source, line.slot), (line.target, line.port))

    def contextMenuEvent(self, event):
        point = event.pos()
        if event.reason() == event.Reason.Keyboard and self.selection:
            id = self.selection[-1]
            card = self.cards[id]
            point = self.to_view(self.places[id] + QPointF(card.width / 2, card.height / 2)).toPoint()
        found, at = self.find(QPointF(point)), self.mapToGlobal(point)
        if not found:
            self.choose([])
            self.menu_wanted.emit("blank", self.make_spot(QPointF(point)), at)
        elif found[0] == "wire":
            self.selection, self.chosen_line = [], (found[1].target, found[1].port)
            self.selection_changed.emit()
            self.update()
            self.menu_wanted.emit("wire", found[1], at)
        else:
            if found[1] not in self.selection:
                self.choose([found[1]])
            self.menu_wanted.emit("node", found[1], at)

    def wheelEvent(self, event):
        turned = event.angleDelta()
        if event.modifiers() & Qt.ControlModifier:
            self.zoom(1.0015 ** turned.y(), event.position())
        else:
            step = event.pixelDelta() if not event.pixelDelta().isNull() else turned / 2
            step = QPoint(step.y(), step.x()) if event.modifiers() & Qt.ShiftModifier else step
            self.follows = False
            self.origin += QPointF(step)
            self.update()
        event.accept()

    # Functions that are dragged here from the lists --------------------------------------------

    def dragEnterEvent(self, event):
        if event.mimeData().hasFormat(FUNCTION):
            event.acceptProposedAction()

    def dragMoveEvent(self, event):
        event.acceptProposedAction()

    def dropEvent(self, event):
        found = self.find(event.position())
        spot = self.make_line_spot(found[1]) if found and found[0] == "wire" else self.make_spot(event.position())
        self.setFocus()
        self.dropped.emit(json.loads(event.mimeData().data(FUNCTION).data()), spot)
        event.acceptProposedAction()

    # Keys ----------------------------------------------------------------------------------

    def keyPressEvent(self, event):
        steps = {Qt.Key_Left: (-1, 0), Qt.Key_Right: (1, 0), Qt.Key_Up: (0, -1), Qt.Key_Down: (0, 1)}
        if event.key() in steps and self.cards:
            self._step(*steps[event.key()])
        elif event.key() in (Qt.Key_Return, Qt.Key_Enter) and self.selection:
            self.opened.emit(self.selection[-1])
        elif event.key() == Qt.Key_Escape:
            self.pull = self.pressed = None
            self.choose([])
            self.update()
        else:
            super().keyPressEvent(event)

    def _step(self, x, y):
        """Go to the closest node in one direction."""
        middles = {id: self.places[id] + QPointF(card.width / 2, card.height / 2) for id, card in self.cards.items()}
        if not self.selection:
            self.choose([next(iter(self.cards))])
            return
        here, found = middles[self.selection[-1]], []
        for id, there in middles.items():
            step = there - here
            along, aside = step.x() * x + step.y() * y, abs(step.x() * y) + abs(step.y() * x)
            if along > 1:
                found.append((along + 2.5 * aside, id))
        if found:
            self.choose([min(found)[1]])
            self.reveal(self.selection[-1])

    def event(self, event):
        if event.type() == QEvent.ToolTip:
            found = self.find(QPointF(event.pos()))
            tip = self._explain(found) if found else ""
            QToolTip.showText(event.globalPos(), tip, self) if tip else QToolTip.hideText()
            return True
        return super().event(event)

    def _explain(self, found):
        if found[0] == "wire":
            line = found[1]
            return f"{self.graph.find_wire(line.source, line.slot) or line.source} → {line.target}"
        card = self.cards[found[1]]
        if found[0] == "in":
            port = next(port for port in card.look.ports if port.name == found[2])
            return f"{port.name} has to be connected" if port.is_needed else port.name
        result = card.describe_result()
        return "\n\n".join(filter(None, [card.look.tip, result and card.result.text]))[:1500]

    # What is on the screen -------------------------------------------------------------------

    def describe_items(self):
        """Nodes, ports and wires with their rectangles in this widget, for the UI map."""
        for id, card in self.cards.items():
            place, scale = self.to_view(self.places[id]), self.scale
            yield {"kind": "node", "name": id, "title": card.look.title, "selected": id in self.selection,
                   "state": card.result.state if card.result else "idle", "shown": card.describe_result(),
                   "rect": QRectF(place.x(), place.y(), card.width * scale, card.height * scale)}
            for kind, ends in ("in", card.ins), ("out", card.outs):
                for key, end in ends.items():
                    point = place + end * scale
                    said = f"{id}.{key}" if kind == "in" else self.graph.find_wire(id, key) or id
                    yield {"kind": kind, "name": said, "rect": QRectF(point.x() - 7, point.y() - 7, 14, 14)}
        for line in self.lines:
            point = self.find_middle(line)
            if point:
                source = self.graph.find_wire(line.source, line.slot) or line.source
                yield {"kind": "wire", "name": f"{source}>{line.target}.{line.port}",
                       "rect": QRectF(point.x() - 4, point.y() - 4, 8, 8)}
