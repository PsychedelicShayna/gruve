"""A movable graph of Python bindings. The document owns wires, the view owns positions."""
from __future__ import annotations

from collections import defaultdict
from math import floor
from pathlib import Path

from PySide6.QtCore import Qt, QPointF, QRectF, Signal, QTimer
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPainterPathStroker, QPen, QTransform
from PySide6.QtWidgets import (
    QApplication, QGraphicsItem, QGraphicsPathItem, QGraphicsScene, QGraphicsView, QVBoxLayout, QWidget,
)

from ...post.files import is_graph
from .theme import GLYPHS, GOLD, INK, MINT, MUTED, RED, SKY, VIOLET, font, label, pen

GRID = "#273343"
SURFACE = "#111822"
LEGIBLE = 11  # A node's title is never drawn smaller than this on screen, however far the graph is zoomed out.
BRIEF = .62   # Below this scale a node shows its title alone. Two lines would no longer fit in it.
MARGIN = 24   # Free pixels around a fitted graph.
W, H = 218, 54
ROWS, ROW = 60, 19   # Where a node's output lines start below its two text lines, and how tall one is.
DX, DY = 290, 96
MIME = "application/x-gruve-function"
COLORS = {"source": MINT, "node": SKY, "paste": GOLD}


def color(box):
    return VIOLET if box.path and is_graph(box.path) else COLORS[box.kind]


def curve(start, end):
    """Cubic connector with horizontal tangents, including wires routed back to the left."""
    path = QPainterPath(start)
    d = min(250., max(36., abs(end.x()-start.x())*.52))
    if end.x() < start.x():
        d = max(94., d)
    path.cubicTo(start + QPointF(d, 0), end - QPointF(d, 0), end)
    return path


def ink(p, rect, text, size, color, weight=400, align=Qt.AlignLeft, least=0):
    """Draw one line. `least` is the smallest size on screen, kept by drawing larger in a small view."""
    p.setPen(QColor(color))
    scale = p.worldTransform().m11()
    size = round(max(size * min(1.25, max(1, 1 / scale)), least / scale))
    p.setFont(font(size, weight))
    p.drawText(rect, align | Qt.AlignVCenter,
               p.fontMetrics().elidedText(text, Qt.ElideRight, int(rect.width())))


def preview(text):
    """Keep the full result in Test. The canvas needs only a short, single-line excerpt."""
    if text is None:
        return "No text"
    if text == "":
        return "Empty text"
    line = " ".join(text[:160].split())
    return (line or "Whitespace") + ("…" if len(text) > 160 else "")


def glyph(p, kind, x, y, paint):
    name = {"source": "input", "paste": "paste", "nested": "graph"}.get(kind, "function")
    ink(p, QRectF(x, y, 18, 18), GLYPHS[name], 14, paint, align=Qt.AlignCenter)


class Block(QGraphicsItem):
    def __init__(self, box, view):
        super().__init__()
        self.box, self.view = box, view
        self.shade = color(box)
        # What the node's own first line declares. None for a graph, a paste or a file that cannot be read.
        self.declared = view.reader(box) if box.kind == "node" else None
        self.ports = self.declared.named if self.declared else ()
        self.problem = self.declared.problem if self.declared else ""
        self.terminal = bool(self.declared and self.declared.terminal)
        # One line per output, readable without hovering: "str", or "story: str" for a field of the returned class.
        self.rows = () if self.problem or not self.declared else self.declared.labels() or ("None · ends here",)
        if box.kind == "source":
            self.rows = ("Transcript",)
        self.height = max(H, 22 + 16 * len(box.wires), ROWS + ROW * len(self.rows) - 2 if self.rows else 0)
        self.setFlags(QGraphicsItem.ItemIsSelectable | QGraphicsItem.ItemSendsGeometryChanges)
        self.setAcceptHoverEvents(True)
        self.setCursor(Qt.OpenHandCursor)
        self.setZValue(2)
        self.label = {"paste": "Paste", "source": "Transcript"}.get(box.kind, box.name)
        self.sub = {"paste": "Into the original window", "source": "Spoken words"}.get(box.kind, Path(box.path).name)
        help_text = f"{box.name} · {box.path or self.sub}"
        if box.kind == "node":
            help_text += "\nDouble-click to open the file"
        if self.problem:
            help_text = f"{self.problem}\n{help_text}"
        elif self.terminal:
            help_text += "\nReturns None: nothing leaves this node"
        elif self.rows and box.kind == "node":
            help_text += "\nOutputs: " + ", ".join(self.rows)
        self.hint = help_text
        self.setToolTip(self.hint)

    def boundingRect(self):
        return QRectF(-11, -7, W+22, self.height+17)

    def input(self, index=0):
        n = max(len(self.box.wires), 1)
        return QPointF(0, self.height / 2 + (index - (n - 1) / 2) * 16)

    def output(self, port=""):
        """Where a wire leaves: the dot of a named output, or the middle for a plain one."""
        if port in self.ports:
            return QPointF(W, ROWS + ROW * self.ports.index(port))
        if self.rows and not self.ports:
            return QPointF(W, ROWS)
        return QPointF(W, self.height / 2 if not self.ports else 18)

    def output_at(self, point):
        """The output under a point of this block: its name, "" for the plain one, or None."""
        if self.terminal or self.problem:
            return None
        for port in self.ports or ("",):
            if (point - self.output(port)).manhattanLength() <= (9 if self.ports else 17):
                return port
        return None

    def itemChange(self, change, value):
        if change == QGraphicsItem.ItemPositionHasChanged:
            self.view.moved(self.box.name)
        return super().itemChange(change, value)

    def status(self):
        """The second line: what the last test left here, or when this node runs."""
        if self.problem:
            return self.problem, RED
        if stat := self.view.receipts.get(self.box.name):
            return stat
        if self.box.name not in self.view.live:
            return "Unused", MUTED
        rule = {"first": "First arrival", "serial": "One at a time", "all": "Join all inputs",
                "race": "First usable text", "each": "Each arrival"}[self.box.when]
        if self.box.kind == "source":
            return self.sub, MUTED
        if self.box.kind == "paste":
            return "Into the original window", MUTED
        return f"{rule} · {self.sub}", MUTED

    def paint(self, p, *_):
        p.setRenderHint(QPainter.Antialiasing)
        hot = self.isSelected() or self.view.snap == self.box.name
        rect = QRectF(0, 0, W, self.height)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor(3, 10, 17, 90))
        p.drawRoundedRect(rect.translated(0, 3), 8, 8)
        if hot:
            glow = QColor(MINT)
            glow.setAlpha(30)
            p.setBrush(glow)
            p.drawRoundedRect(rect.adjusted(-3, -3, 3, 3), 10, 10)
        p.setBrush(QColor("#1f2c3a" if hot else "#1c2532"))
        p.setPen(pen(MINT if hot else "#607389" if self.isUnderMouse() else "#34455a", 1.5 if hot else 1))
        p.drawRoundedRect(rect, 7, 7)
        glyph(p, "nested" if self.shade == VIOLET else self.box.kind, 11,
              (self.height - 18) / 2 if p.worldTransform().m11() < BRIEF else 9, self.shade)
        exported = self.box.name in self.view.diagram.outputs
        brief = p.worldTransform().m11() < BRIEF
        top, tall = (0, self.height) if brief else (7, 22)
        if not brief:
            ink(p, QRectF(35, 7, W - (112 if exported else 46), 22), self.label, 13, INK, 600)
        else:
            ink(p, QRectF(31, 0, W - 37, self.height), self.label, 13, INK, 600, least=LEGIBLE)
        if exported and not brief:
            ink(p, QRectF(W-80, top, 69, tall), "RETURNED", 10, MINT, 600, align=Qt.AlignRight)
        if not brief:
            text, shade = self.status()
            ink(p, QRectF(13, 29, W-26, 18), text, 11, shade)
        if self.box.kind != "source":
            for i in range(max(1, len(self.box.wires))):
                p.setPen(pen(self.shade, 1.6))
                p.setBrush(QColor(SURFACE))
                p.drawEllipse(self.input(i), 4, 4)
        if len(getattr(self.declared, "inputs", ())) > 1 and not brief:
            for i, name in enumerate(self.declared.inputs[:len(self.box.wires)]):
                spot = self.input(i)
                ink(p, QRectF(spot.x() + 8, spot.y() - 8, 90, 16), name, 10, MUTED)
        if self.problem:
            return  # Nothing is known about a broken node.
        if not brief:
            for index, row in enumerate(self.rows):
                name, _, kind = row.partition(": ") if self.ports else ("", "", row)
                line = QRectF(13, ROWS + ROW * index - 9, W - 26, 18)
                # The type is muted and the name is not, so "story: str" reads as a name with its type.
                ink(p, line, kind if not name else f"{name}: {kind}", 12, MUTED if self.terminal else INK, 600, align=Qt.AlignRight)
        if self.terminal:
            return  # Nothing leaves a node that returns None.
        for port in self.ports or ("",):
            spot = self.output(port)
            p.setBrush(QColor(self.shade))
            p.setPen(pen(SURFACE, 2))
            p.drawEllipse(spot, 5 if not port else 4.5, 5 if not port else 4.5)
        if self.ports and any(w.name == self.box.name and not w.port for b in self.view.diagram.boxes for w in b.wires):
            # A wire without a name carries the whole returned object. It leaves from the title line.
            p.drawEllipse(self.output(""), 4, 4)


class Cable(QGraphicsPathItem):
    def __init__(self, start, end, index):
        super().__init__()
        self.start, self.end, self.index = start, end, index
        self.wire = end.box.wires[index]
        self.setFlag(QGraphicsItem.ItemIsSelectable)
        self.setAcceptHoverEvents(True)
        self.setCursor(Qt.PointingHandCursor)
        self.setToolTip(f"{self.wire.code()} → {end.box.name}\nSelect for arrival and port settings")
        self.update_path()

    def update_path(self):
        self.setPath(curve(self.start.mapToScene(self.start.output(self.wire.port)),
                           self.end.mapToScene(self.end.input(self.index))))

    def shape(self):
        pen = QPainterPathStroker()
        pen.setWidth(17)
        shape = pen.createStroke(self.path())
        if self.wire.port:
            shape.addRect(self.tag())
        return shape

    def tag(self):
        center = self.path().pointAtPercent(.5)
        wide = min(160, max(70, 9 * len(self.wire.port or "") + 18))   # Room for the whole name of the output.
        return QRectF(center.x() - wide / 2, center.y()-11, wide, 22)

    def boundingRect(self):
        rect = self.path().boundingRect().adjusted(-10,-10,10,10)
        return rect.united(self.tag()) if self.wire.port else rect

    def paint(self, p, *_):
        p.setRenderHint(QPainter.Antialiasing)
        hot = self.isSelected() or self.isUnderMouse()
        visible = self.end.box.name in self.end.view.live
        tint = QColor(self.start.shade if visible else "#53657b")
        if hot:
            p.setPen(pen("#2b4654", 7))
            p.drawPath(self.path())
        tint.setAlpha(255 if hot else 174)
        p.setPen(QPen(tint, 3 if hot else 2, Qt.SolidLine if visible else Qt.DashLine, Qt.RoundCap))
        p.drawPath(self.path())
        if self.wire.port:
            p.setPen(QPen(tint, 1))
            p.setBrush(QColor(SURFACE))
            p.drawRoundedRect(self.tag(), 7, 7)
            ink(p, self.tag().adjusted(4,0,-4,0), self.wire.port, 11, INK, 500, align=Qt.AlignCenter)


def zoom(view, pos, factor, least, most):
    """Make everything larger or smaller around one place on the view, which stays where it is.

    Qt can do this by itself, but it takes the last mouse move that its own handler saw. A canvas that
    handles the mouse itself never passes those on, so the view jumped to wherever that handler ran last.
    """
    now = view.transform().m11()
    factor = max(least, min(most, now * factor)) / now
    if factor == 1:
        return
    point = view.viewportTransform().inverted()[0].map(pos)
    view.setTransformationAnchor(QGraphicsView.NoAnchor)
    view.scale(factor, factor)
    away = view.viewportTransform().map(point) - pos
    for bar, step in ((view.horizontalScrollBar(), away.x()), (view.verticalScrollBar(), away.y())):
        bar.setValue(bar.value() + round(step))


class Canvas(QGraphicsView):
    picked = Signal(object)
    action = Signal(str, object)
    layout_changed = Signal()

    def __init__(self):
        super().__init__()
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setScene(QGraphicsScene(self))
        self.setAccessibleName("Post-processor graph")
        self.editable = True
        self.setStyleSheet(f"background:{SURFACE}; border:0;")
        self.setMinimumSize(160, 96)
        self.setRenderHint(QPainter.Antialiasing)
        self.setViewportUpdateMode(QGraphicsView.FullViewportUpdate)
        self.setResizeAnchor(QGraphicsView.NoAnchor)
        self.setAcceptDrops(True)
        self.setFocusPolicy(Qt.StrongFocus)
        self.diagram = None
        self.reader = lambda box: None  # Studio sets this: the Signature of a node's file, or None.
        self.blocks, self.receipts, self.paths = {}, {}, []
        self.links = defaultdict(list)
        self.snap = self.lead = self.pan = self.drag = None
        self.still = False  # Set while a panel opens over the canvas. Nothing may move then.
        self.moving = self.loading = False
        self.scene().selectionChanged.connect(self.selection)

    def drawBackground(self, p, rect):
        p.fillRect(rect, QColor(SURFACE))
        p.setPen(pen(GRID, 1.5))
        step = 22 if self.transform().m11() > .62 else 44
        left, top = floor(rect.left()/step)*step, floor(rect.top()/step)*step
        for y in range(top, int(rect.bottom())+1, step):
            p.drawPoints([QPointF(x, y) for x in range(left, int(rect.right())+1, step)])

    @staticmethod
    def layout_for(diagram):
        levels, groups, result = {}, defaultdict(list), {}
        for box in diagram.ordered():
            level = max((levels[w.name] + 1 for w in box.wires), default=0)
            levels[box.name] = level
            groups[level].append(box.name)
        x = 0
        for level, group in sorted(groups.items()):
            # Leave enough room for an editable port label between columns.
            if level:
                named = any(w.port for n in group for w in diagram.names[n].wires)
                x += DX + (72 if named else 0)
            y = -sum(max(DY, 62+16*len(diagram.names[n].wires)) for n in group)/2
            for name in group:
                result[name] = (x, y)
                y += max(DY, 62+16*len(diagram.names[name].wires))
        return result

    def show_diagram(self, diagram, positions=None, focus=None, *, fit=True):
        self.loading = True
        self.lead = self.snap = self.pan = self.drag = None
        self.moving = False
        self.viewport().unsetCursor()
        self.links.clear()
        self.paths.clear()
        self.blocks.clear()
        self.scene().clear()
        self.diagram = diagram
        self.live = diagram.needed()
        self.receipts = {}
        layout = self.layout_for(diagram)
        for box in diagram.boxes:
            block = self.blocks[box.name] = Block(box, self)
            self.scene().addItem(block)
            block.setPos(*((positions or {}).get(box.name) or layout[box.name]))
        for box in diagram.boxes:
            for i, wire in enumerate(box.wires):
                link = Cable(self.blocks[wire.name], self.blocks[box.name], i)
                self.links[wire.name].append(link)
                self.links[box.name].append(link)
                self.paths.append(link)
                self.scene().addItem(link)
        # Qt centres a plane that is smaller than the window, so it stays larger at every scale.
        self.setSceneRect(self.scene().itemsBoundingRect().adjusted(-20000, -20000, 20000, 20000))
        self.loading = False
        if focus in self.blocks:
            self.blocks[focus].setSelected(True)
        elif isinstance(focus, tuple):
            for item in self.paths:
                if (item.end.box.name, item.index) == focus:
                    item.setSelected(True)
                    break
        self.selection()
        if fit:
            self.fit()
            QTimer.singleShot(0, self, self.fit)

    def stale(self):
        """Whether a node's file now declares other inputs or outputs than the ones drawn."""
        return any(block.box.kind == "node" and self.reader(block.box) != block.declared for block in self.blocks.values())

    def positions(self):
        return {key: (round(block.x()), round(block.y())) for key, block in self.blocks.items()}

    def placement(self, diagram, key, point):
        """Keep a dropped node near the pointer without covering another node."""
        positions = self.positions()
        if point is None:
            x, y = self.layout_for(diagram)[key]
        else:
            x, y = round(point.x() - W/2), round(point.y() - H/2)
        occupied = [block.sceneBoundingRect() for block in self.blocks.values()]
        while any(rect.intersects(QRectF(x-18, y-14, W+36, H+28)) for rect in occupied):
            y += DY
        positions[key] = (x, y)
        return positions

    def resizeEvent(self, event):
        """A pane that changes size shows the whole graph again. A panel that opens over it moves nothing."""
        super().resizeEvent(event)
        if not self.still and not (self.drag or self.lead or self.pan is not None):
            self.fit()

    def fit(self):
        """Show the whole graph with a margin, never larger than life."""
        if not self.blocks or self.viewport().width() < 40:
            return
        bounds = self.scene().itemsBoundingRect()
        # A narrow canvas keeps less air at its sides, so that four nodes still show their names.
        side = MARGIN if self.viewport().width() >= 520 else 12
        wide, high = self.viewport().width() - 2 * side, self.viewport().height() - 2 * MARGIN + 14
        scaling = max(.1, min(1.0, wide / bounds.width(), high / bounds.height()))
        self.setTransform(QTransform.fromScale(scaling, scaling))
        self.centerOn(bounds.center())

    def zoom(self, factor):
        zoom(self, QPointF(self.viewport().rect().center()), factor, .1, 2.5)

    def wheelEvent(self, event):
        zoom(self, event.position(), 1.12 ** (event.angleDelta().y() / 120), .1, 2.5)
        event.accept()

    def moved(self, name):
        if not self.loading:
            self.moving = True
            for wire in self.links[name]:
                wire.update_path()

    def selected_key(self):
        items = self.scene().selectedItems()
        if not items:
            return None
        first = items[0]
        return first.box.name if isinstance(first, Block) else (first.end.box.name, first.index)

    def selection(self):
        if not self.loading:
            self.picked.emit(self.selected_key())

    def receipts_for(self, events):
        for key in self.receipts:
            self.blocks[key].setToolTip(self.blocks[key].hint)
        self.receipts.clear()
        values, times, first = defaultdict(int), defaultdict(int), {}
        for event in events:
            key = event["name"]
            if key not in self.blocks:
                continue
            if event["state"] == "value":
                if not values[key]:
                    first[key] = preview(event["text"])
                values[key] += 1
            elif event["state"] == "finished":
                times[key] += event["duration"]
            elif event["state"] == "error":
                self.receipts[key] = ("Candidate failed", GOLD)
            elif event["state"] == "withdrawn":
                self.receipts[key] = ("Result ignored", GOLD)
            elif event["state"] == "done" and key not in self.receipts:
                n = values[key]
                summary = f"{n} value{'s' if n != 1 else ''}  ·  {times[key]} ms"
                block = self.blocks[key]
                block.setToolTip(f"{block.hint}\n{summary}")
                label = first.get(key, "No output")
                if n > 1:
                    label = f"1/{n}  {label}"
                self.receipts[key] = (label, MINT if n else MUTED)
        self.viewport().update()

    def target(self, scene_pos):
        for name, block in self.blocks.items():
            if block.box.kind != "source" and block.boundingRect().contains(block.mapFromScene(scene_pos)):
                return name
        return None

    def mousePressEvent(self, event):
        self.drag = None
        pos = event.position().toPoint()
        item = self.itemAt(pos)
        point = self.mapToScene(pos)
        if self.editable and event.button() == Qt.LeftButton and isinstance(item, Block):
            relative = item.mapFromScene(point)
            if (port := item.output_at(relative)) is not None:
                ghost = self.scene().addPath(QPainterPath(), pen(item.shade, 2.5))
                self.lead = (item, ghost, port)
                self.viewport().setCursor(Qt.CrossCursor)
                return
        if event.button() == Qt.LeftButton and isinstance(item, Block):
            # Qt can send mouse moves during selection/relayout. Gate movement
            # on a real pointer drag, measured in screen pixels at every zoom.
            self.drag = item, event.globalPosition(), item.pos(), self.transform().m11()
            self.moving = False
            if item.isSelected():
                self.selection()
            else:
                self.scene().clearSelection()
                item.setSelected(True)
            event.accept()
            return
        if event.button() == Qt.MiddleButton or (event.button() == Qt.LeftButton and item is None):
            self.scene().clearSelection()
            self.pan = pos
            self.viewport().setCursor(Qt.ClosedHandCursor)
            return
        if event.button() == Qt.LeftButton and item and item.isSelected():
            self.selection()
        super().mousePressEvent(event)

    def mouseMoveEvent(self, event):
        pos = event.position().toPoint()
        if self.drag:
            if event.buttons() & Qt.LeftButton:
                self.drag_to(event.globalPosition())
            return
        if self.lead:
            item, ghost, port = self.lead
            point = self.mapToScene(pos)
            self.snap = self.target(point)
            if self.snap:
                end = self.blocks[self.snap]
                point = end.mapToScene(end.input())
            ghost.setPath(curve(item.mapToScene(item.output(port)), point))
            self.viewport().update()
            return
        if self.pan is not None:
            delta, self.pan = pos-self.pan, pos
            for bar, step in ((self.horizontalScrollBar(), delta.x()), (self.verticalScrollBar(), delta.y())):
                bar.setValue(bar.value()-step)
            return
        super().mouseMoveEvent(event)

    def drag_to(self, point):
        block, start, origin, scale = self.drag
        delta = point - start
        if not self.moving and delta.manhattanLength() < QApplication.startDragDistance():
            return
        self.viewport().setCursor(Qt.ClosedHandCursor)
        block.setPos(origin + delta / scale)

    def mouseReleaseEvent(self, event):
        if self.drag and event.button() == Qt.LeftButton:
            self.drag_to(event.globalPosition())
            block, _, origin, _ = self.drag
            self.drag = None
            self.viewport().unsetCursor()
            if self.moving and block.pos() != origin:
                self.layout_changed.emit()
            self.moving = False
            return
        if self.lead:
            block, ghost, port = self.lead
            target = self.target(self.mapToScene(event.position().toPoint()))
            self.scene().removeItem(ghost)
            self.lead = self.snap = None
            self.viewport().unsetCursor()
            if target:
                self.action.emit("connect", ((block.box.name, port) if port else block.box.name, target))
            else:
                self.action.emit("add", (block.box.name, self.mapToScene(event.position().toPoint())))
            return
        if self.pan is not None:
            self.pan = None
            self.viewport().unsetCursor()
            return
        super().mouseReleaseEvent(event)

    def mouseDoubleClickEvent(self, event):
        item = self.itemAt(event.position().toPoint())
        if isinstance(item, Block):
            self.action.emit("open", item.box.name)
            return
        super().mouseDoubleClickEvent(event)

    def contextMenuEvent(self, event):
        point = event.pos()
        item = self.itemAt(point)
        if event.reason() == event.Reason.Keyboard:
            chosen = self.scene().selectedItems()
            item = chosen[0] if chosen else None
            point = self.mapFromScene(item.sceneBoundingRect().center()) if item else self.viewport().rect().center()
        if not item or not item.isSelected():
            self.scene().clearSelection()
            if item:
                item.setSelected(True)
        self.action.emit("menu", (self.selected_key(), self.mapToScene(point)))
        event.accept()

    def keyPressEvent(self, event):
        if event.key() == Qt.Key_Menu or event.key() == Qt.Key_F10 and event.modifiers() & Qt.ShiftModifier:
            selected = self.scene().selectedItems()
            point = selected[0].sceneBoundingRect().center() if selected else self.mapToScene(self.viewport().rect().center())
            self.action.emit("menu", (self.selected_key(), point))
        elif self.editable and event.key() in (Qt.Key_Delete, Qt.Key_Backspace):
            self.action.emit("remove", self.selected_key())
        elif event.key() in (Qt.Key_Enter, Qt.Key_Return):
            self.action.emit("open", self.selected_key())
        elif event.key() == Qt.Key_F:
            self.fit()
        else:
            super().keyPressEvent(event)

    def dragEnterEvent(self, event):
        if event.mimeData().hasFormat(MIME):
            event.acceptProposedAction()

    dragMoveEvent = dragEnterEvent

    def dropEvent(self, event):
        if event.mimeData().hasFormat(MIME):
            point = self.mapToScene(event.position().toPoint())
            self.action.emit("drop", (bytes(event.mimeData().data(MIME)).decode(), point))
            event.acceptProposedAction()


class Stage(QWidget):
    """The canvas, or the reason there is no picture, in the place where the picture was."""

    def __init__(self, canvas):
        super().__init__()
        self.canvas = canvas
        layout = QVBoxLayout(self)
        layout.setContentsMargins(0, 0, 0, 0)
        layout.addWidget(canvas)
        self.paused = label("", 13, RED, wrap=True)
        self.paused.setAlignment(Qt.AlignCenter)
        self.paused.setParent(self)
        self.paused.setStyleSheet(f"background:{SURFACE}; color:{RED}; padding:24px;")
        self.paused.hide()
        self.setMinimumSize(canvas.minimumSize())

    def pause(self, reason):
        self.paused.setText(reason and f"Graph paused\n\n{reason}")
        self.paused.setVisible(bool(reason))
        self.paused.raise_()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.paused.setGeometry(self.rect())
