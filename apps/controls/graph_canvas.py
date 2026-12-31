"""A movable graph of Python bindings. The document owns wires, the view owns positions."""
from __future__ import annotations

from collections import defaultdict
from math import floor
from pathlib import Path

from PySide6.QtCore import Qt, QPointF, QRectF, Signal, QTimer
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPainterPathStroker, QPen, QTransform
from PySide6.QtWidgets import QApplication, QGraphicsItem, QGraphicsPathItem, QGraphicsScene, QGraphicsView

from .theme import GOLD, INK, MINT, MUTED, SKY, font, pen

VIOLET = "#c5abff"
GRID = "#273343"
SURFACE = "#111822"
W, H = 178, 86
DX, DY = 224, 120
MIME = "application/x-gruve-function"
COLORS = {"source": MINT, "node": SKY, "paste": GOLD}


def color(box):
    return VIOLET if box.path.endswith(".post.py") else COLORS[box.kind]


def curve(start, end):
    """Cubic connector with horizontal tangents, including wires routed back to the left."""
    path = QPainterPath(start)
    d = min(250., max(36., abs(end.x()-start.x())*.52))
    if end.x() < start.x():
        d = max(94., d)
    path.cubicTo(start + QPointF(d, 0), end - QPointF(d, 0), end)
    return path


def ink(p, rect, text, size, color, weight=400, face="Fira Sans", align=Qt.AlignLeft):
    p.setPen(QColor(color))
    size = round(size * min(1.25, max(1, 1 / p.worldTransform().m11())))
    p.setFont(font(size, weight, face=face))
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
    p.save()
    p.translate(x, y)
    p.setPen(pen(paint, 1.65))
    p.setBrush(Qt.NoBrush)
    if kind == "source":
        for i, h in enumerate((3, 8, 5, 11, 5, 7, 3)):
            p.drawLine(QPointF(2+i*3, 11-h*.8), QPointF(2+i*3, 11+h*.8))
    elif kind == "paste":
        p.drawRoundedRect(QRectF(4, 4, 14, 16), 3, 3)
        p.setBrush(QColor(SURFACE))
        p.drawRoundedRect(QRectF(8, 2, 6, 5), 1, 1)
        p.drawLine(8, 11, 14, 11)
        p.drawLine(8, 15, 12, 15)
    elif kind == "nested":
        for y2 in (5, 17):
            p.drawPath(curve_icon(QPointF(5, 11), QPointF(17, y2)))
            p.drawEllipse(QPointF(18, y2), 2.3, 2.3)
        p.drawEllipse(QPointF(4, 11), 2.3, 2.3)
    else:
        ink(p, QRectF(0, 0, 22, 22), "ƒ", 21, paint, 600, align=Qt.AlignCenter)
    p.restore()


def curve_icon(a, b):
    path = QPainterPath(a)
    path.cubicTo(QPointF(12, a.y()), QPointF(10, b.y()), b)
    return path


class Block(QGraphicsItem):
    def __init__(self, box, view):
        super().__init__()
        self.box, self.view = box, view
        self.shade = color(box)
        self.height = max(H, 24 + 16 * len(box.wires))
        self.setFlags(QGraphicsItem.ItemIsSelectable | QGraphicsItem.ItemSendsGeometryChanges)
        self.setAcceptHoverEvents(True)
        self.setCursor(Qt.OpenHandCursor)
        self.setZValue(2)
        self.label = {"paste": "Paste in order", "source": "Transcript"}.get(box.kind, box.name)
        self.sub = {"paste": "Original window", "source": "Spoken words"}.get(box.kind, Path(box.path).name)
        help_text = f"{box.name} · {box.path or self.sub}"
        if box.kind == "node":
            help_text += "\nDouble-click to open the file"
        self.hint = help_text
        self.setToolTip(self.hint)

    def boundingRect(self):
        return QRectF(-11, -7, W+22, self.height+17)

    def input(self, index=0):
        n = max(len(self.box.wires), 1)
        return QPointF(0, self.height / 2 + (index - (n - 1) / 2) * 16)

    def output(self):
        return QPointF(W, self.height / 2)

    def itemChange(self, change, value):
        if change == QGraphicsItem.ItemPositionHasChanged:
            self.view.moved(self.box.name)
        return super().itemChange(change, value)

    def paint(self, p, *_):
        p.setRenderHint(QPainter.Antialiasing)
        hot = self.isSelected() or self.view.snap == self.box.name
        rect = QRectF(0, 0, W, self.height)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor(3, 10, 17, 105))
        p.drawRoundedRect(rect.translated(0, 4), 13, 13)
        if hot:
            glow = QColor(self.shade)
            glow.setAlpha(34)
            p.setBrush(glow)
            p.drawRoundedRect(rect.adjusted(-4,-4,4,4), 15, 15)
        p.setBrush(QColor("#213140" if hot else "#1b2635"))
        p.setPen(pen(self.shade if hot else "#607389" if self.isUnderMouse() else "#36495e", 1.5 if hot else 1))
        p.drawRoundedRect(rect, 12, 12)
        tint = QColor(self.shade)
        tint.setAlpha(26)
        p.setBrush(tint)
        p.setPen(Qt.NoPen)
        p.drawRoundedRect(QRectF(12, 12, 29, 29), 8, 8)
        glyph(p, "nested" if self.box.path.endswith(".post.py") else self.box.kind, 15, 15, self.shade)
        compact = p.worldTransform().m11() < .65
        if compact:
            # At overview scale leave the path in the inspector and the tooltip.
            title = "Paste" if self.box.kind == "paste" else self.label
            ink(p, QRectF(47, 5, W-53, 42), title, 20, INK, 500)
        else:
            ink(p, QRectF(47, 6, W-53, 24), self.label, 15, INK, 500)
            ink(p, QRectF(47, 28, W-54, 20), self.sub, 12, MUTED)
        stat = self.view.receipts.get(self.box.name)
        if stat:
            text, shade = stat
        elif self.box.name not in self.view.live:
            text, shade = "Unused", MUTED
        elif self.box.kind == "node" or self.box.when != "each":
            text, shade = {"first": "First arrival", "serial": "One at a time",
                           "all": "Join all inputs", "race": "First usable text", "each": "Each arrival"}[self.box.when], self.shade
        else:
            text, shade = ("Input", MINT) if self.box.kind == "source" else ("On dictation", GOLD)
        p.setPen(pen("#334255", 1))
        p.drawLine(13, self.height-33, W-13, self.height-33)
        exported = self.box.name in self.view.diagram.outputs and self.box.kind != "paste"
        ink(p, QRectF(12, self.height-30, W-65 if exported else W-24, 25), text,
            17 if compact else 13, shade, 500)
        if exported:
            ink(p, QRectF(W-52, self.height-30, 39, 25), "OUT", 10, MINT, 600, align=Qt.AlignRight)
        if self.box.kind != "source":
            for i in range(max(1, len(self.box.wires))):
                p.setPen(pen(self.shade, 1.8))
                p.setBrush(QColor(SURFACE))
                p.drawEllipse(self.input(i), 5, 5)
        p.setBrush(QColor(self.shade))
        p.setPen(pen(SURFACE, 2))
        p.drawEllipse(self.output(), 6.5, 6.5)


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
        self.setPath(curve(self.start.mapToScene(self.start.output()), self.end.mapToScene(self.end.input(self.index))))

    def shape(self):
        pen = QPainterPathStroker()
        pen.setWidth(17)
        shape = pen.createStroke(self.path())
        if self.wire.port:
            shape.addRect(self.tag())
        return shape

    def tag(self):
        center = self.path().pointAtPercent(.5)
        return QRectF(center.x()-35, center.y()-11, 70, 22)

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
        self.setStyleSheet(f"background:{SURFACE};border:1px solid #303e51;border-radius:10px")
        self.setRenderHint(QPainter.Antialiasing)
        self.setViewportUpdateMode(QGraphicsView.FullViewportUpdate)
        self.setResizeAnchor(QGraphicsView.AnchorViewCenter)
        self.setAcceptDrops(True)
        self.setFocusPolicy(Qt.StrongFocus)
        self.diagram = None
        self.blocks, self.receipts, self.paths = {}, {}, []
        self.links = defaultdict(list)
        self.snap = self.lead = self.pan = self.drag = None
        self.auto_fit = True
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
            y = -sum(max(DY, 70+16*len(diagram.names[n].wires)) for n in group)/2
            for name in group:
                result[name] = (x, y)
                y += max(DY, 70+16*len(diagram.names[name].wires))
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
        self.setSceneRect(self.scene().itemsBoundingRect().adjusted(-3000,-1800,3000,1800))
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
            self.auto_fit = True
            self.fit()
            QTimer.singleShot(0, self, self.fit_if_needed)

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
        super().resizeEvent(event)
        self.fit_if_needed()

    def fit_if_needed(self):
        if self.auto_fit and not (self.drag or self.lead or self.pan is not None):
            self.fit()

    def fit(self):
        self.auto_fit = True
        if not self.blocks or self.viewport().width() < 40:
            return
        bounds = self.scene().itemsBoundingRect().adjusted(-18,-8,18,8)
        scaling = min(1.15, self.viewport().width()/bounds.width(), self.viewport().height()/bounds.height())
        self.setTransform(QTransform.fromScale(scaling, scaling))
        self.centerOn(bounds.center())

    def zoom(self, factor):
        if (factor > 1 or self.transform().m11() * factor >= .1) and self.transform().m11() * factor <= 2.5:
            self.auto_fit = False
            self.setTransformationAnchor(QGraphicsView.AnchorUnderMouse)
            self.scale(factor, factor)
            self.setTransformationAnchor(QGraphicsView.AnchorViewCenter)

    def wheelEvent(self, event):
        self.zoom(1.12 if event.angleDelta().y() > 0 else 1/1.12)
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
            if (relative-item.output()).manhattanLength() <= 17:
                ghost = self.scene().addPath(QPainterPath(), pen(item.shade, 2.5))
                self.lead = (item, ghost)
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
            item, ghost = self.lead
            point = self.mapToScene(pos)
            self.snap = self.target(point)
            if self.snap:
                end = self.blocks[self.snap]
                point = end.mapToScene(end.input())
            ghost.setPath(curve(item.mapToScene(item.output()), point))
            self.viewport().update()
            return
        if self.pan is not None:
            delta, self.pan = pos-self.pan, pos
            if not delta.isNull():
                self.auto_fit = False
            for bar, step in ((self.horizontalScrollBar(), delta.x()), (self.verticalScrollBar(), delta.y())):
                bar.setValue(bar.value()-step)
            return
        super().mouseMoveEvent(event)

    def drag_to(self, point):
        block, start, origin, scale = self.drag
        delta = point - start
        if not self.moving and delta.manhattanLength() < QApplication.startDragDistance():
            return
        self.auto_fit = False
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
            block, ghost = self.lead
            target = self.target(self.mapToScene(event.position().toPoint()))
            self.scene().removeItem(ghost)
            self.lead = self.snap = None
            self.viewport().unsetCursor()
            if target:
                self.action.emit("connect", (block.box.name, target))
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
