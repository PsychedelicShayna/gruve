"""The canvas: every node of a graph as a movable card, every edge as a line between two pins.

It only draws and reports. A drag from a pin, a double-click or Delete becomes a signal, the window
asks the document to change the source, and the canvas is drawn again from what the source then says.

After a run each node keeps what it gave under its card and each edge shows whether an envelope went
along it, so the canvas reads like the tuple with its values filled in.
"""
import math

from PySide6.QtCore import QPoint, QPointF, QRect, QRectF, Qt, QTimer, QVariantAnimation, Signal
from PySide6.QtGui import QBrush, QColor, QFontMetricsF, QPainter, QPainterPath, QPainterPathStroker, QPen
from PySide6.QtWidgets import QGraphicsItem, QGraphicsObject, QGraphicsPathItem, QGraphicsScene, QGraphicsView

from . import theme

GRID = 10
PIN = 5.5
PLUS = 9         # Radius of the plus in the middle of an edge that puts a node there.
STRIP = 26       # Height of the value shown under a node after a run.
OUTPUT_ROW = 20


def envelope_line(envelope):
    """An envelope in one line, as short as it can be said."""
    if envelope is None:
        return ''
    if envelope.is_just:
        return ' '.join(envelope.text.split()) or '(empty text)'
    return f'Nothing · {envelope.why}' if envelope.why else 'Nothing'


class NodeItem(QGraphicsObject):
    def __init__(self, canvas, name, text='', kind='python', outputs=(), inputs=0, gate='each',
                 is_result=False, doc=''):
        super().__init__()
        self.canvas, self.name, self.text, self.kind = canvas, name, text, kind
        self.outputs, self.inputs, self.gate, self.is_result = tuple(outputs), inputs, gate, is_result
        self.is_heard = name == 'heard'
        self.state, self.value, self.runs, self.seconds = 'waiting', None, 0, 0.0
        self.edges = []
        self.setFlags(QGraphicsItem.ItemIsMovable | QGraphicsItem.ItemIsSelectable
                      | QGraphicsItem.ItemSendsGeometryChanges)
        self.setAcceptHoverEvents(True)
        self.setZValue(2)
        self.setToolTip(doc or '')
        self._measure()

    def _measure(self):
        title = QFontMetricsF(theme.font(14, 600)).horizontalAdvance(self.name)
        text = QFontMetricsF(theme.mono(11)).horizontalAdvance(self.text)
        names = max((QFontMetricsF(theme.mono(10)).horizontalAdvance(o) for o in self.outputs), default=0)
        wide = max(title + (58 if self.is_heard else 34), min(text, 206) + 34, 150) + (names + 14 if names else 0)
        self.width = math.ceil(min(wide, 330) / GRID) * GRID
        rows = len(self.outputs) if len(self.outputs) > 1 else 0
        self.height = max(56, 24 + rows * OUTPUT_ROW + 8) if rows else 56
        badge = self.gate if self.shows_gate else ''
        self.badge = QFontMetricsF(theme.mono(10, 600)).horizontalAdvance(badge) + 14 if badge else 0

    @property
    def shows_gate(self):
        return not self.is_heard and (self.inputs > 1 or self.gate != 'each')

    @property
    def has_strip(self):
        return self.state != 'waiting'

    @property
    def strip_width(self):
        """The value under a node may be wider than a small node, up to the next column."""
        return max(self.width - 12, 178)

    # Where things are, in the item's own coordinates.

    def body(self):
        return QRectF(0, 0, self.width, self.height)

    def badge_rect(self):
        return QRectF(-self.badge - 3, self.height / 2 - 9, self.badge, 18)

    def in_point(self):
        return QPointF(-self.badge - 3 if self.badge else 0, self.height / 2)

    def out_point(self, output=None):
        if len(self.outputs) > 1 and output in self.outputs:
            return QPointF(self.width, 30 + self.outputs.index(output) * OUTPUT_ROW)
        return QPointF(self.width, self.height / 2)

    def out_pins(self):
        if len(self.outputs) > 1:
            return [(output, self.out_point(output)) for output in self.outputs]
        return [(self.outputs[0] if self.outputs else None, self.out_point())]

    def part_at(self, point):
        """What of the node is at this point: ('out', output), ('gate',) or None for the card itself."""
        for output, pin in self.out_pins():
            if (point - pin).manhattanLength() <= 14:
                return ('out', output)
        if self.badge and self.badge_rect().adjusted(-2, -3, 2, 3).contains(point):
            return ('gate',)
        return None

    def boundingRect(self):
        below = STRIP + 4 if self.has_strip else 0
        wide = max(self.width, self.strip_width + 12) if self.has_strip else self.width
        return QRectF(-self.badge - 12, -6, wide + self.badge + 24, self.height + below + 22)

    def shape(self):
        path = QPainterPath()
        path.addRect(QRectF(-self.badge - 8, 0, self.width + self.badge + 18, self.height))
        if self.has_strip:
            path.addRect(QRectF(6, self.height, self.strip_width, STRIP))
        return path

    def itemChange(self, change, value):
        if change == QGraphicsItem.ItemPositionChange:
            return QPointF(round(value.x() / GRID) * GRID, round(value.y() / GRID) * GRID)
        if change == QGraphicsItem.ItemPositionHasChanged:
            for edge in self.edges:
                edge.follow()
        return super().itemChange(change, value)

    # Drawing.

    def paint(self, painter, option, widget=None):
        painter.setRenderHint(QPainter.Antialiasing)
        stripe = theme.KINDS.get(self.kind, theme.KINDS['python'])[0] if not self.is_heard else theme.INK
        dim = self.state == 'skipped'
        painter.setOpacity(0.5 if dim else 1.0)
        body = self.body()
        radius = self.height / 2 if self.is_heard else 11
        border, width, style = theme.EDGE, 1.2, Qt.SolidLine
        if self.state == 'running':
            glow = 110 + int(90 * math.sin(self.canvas.phase * 2 * math.pi))
            painter.setPen(QPen(theme.color(theme.SKY, glow), 5))
            painter.setBrush(Qt.NoBrush)
            painter.drawRoundedRect(body.adjusted(-2, -2, 2, 2), radius + 2, radius + 2)
            border, width = theme.SKY, 1.6
        elif self.state == 'failed':
            border, width = theme.RED, 1.6
        elif self.state == 'cancelled':
            border, width, style = theme.GOLD, 1.4, Qt.DashLine
        elif self.state == 'done':
            border = '#3f6f66'
        if self.isSelected():
            border, width = theme.INK, 1.8
        if self.kind == 'graph':  # A graph inside: a second card shows behind it.
            painter.setPen(QPen(theme.color(theme.EDGE), 1.2))
            painter.setBrush(theme.color('#19202b'))
            painter.drawRoundedRect(body.translated(5, 5), radius, radius)
        painter.setPen(QPen(theme.color(border), width, style))
        painter.setBrush(theme.color(theme.RAISED))
        painter.drawRoundedRect(body, radius, radius)
        if self.is_heard:
            self._paint_heard(painter, body)
        else:
            clip = QPainterPath()
            clip.addRoundedRect(body, radius, radius)
            painter.save()
            painter.setClipPath(clip)
            painter.fillRect(QRectF(0, 0, 4.5, self.height), theme.color(stripe))
            painter.restore()
            painter.setPen(theme.color(theme.INK))
            painter.setFont(theme.font(14, 600))
            painter.drawText(QPointF(16, 23), self.name)
            painter.setPen(theme.color(theme.MUTED))
            painter.setFont(theme.mono(11))
            room = self.width - 28 - (self._output_room() if len(self.outputs) > 1 else 0)
            shown = QFontMetricsF(theme.mono(11)).elidedText(self.text, Qt.ElideRight, room)
            painter.drawText(QPointF(16, 42), shown)
        self._paint_pins(painter, stripe)
        if self.badge:
            painter.setPen(Qt.NoPen)
            painter.setBrush(theme.color(theme.GOLD))
            painter.drawRoundedRect(self.badge_rect(), 9, 9)
            painter.setPen(theme.color('#2b2410'))
            painter.setFont(theme.mono(10, 600))
            painter.drawText(self.badge_rect(), Qt.AlignCenter, self.gate)
        if self.is_result:
            painter.setPen(theme.color(theme.FAINT))
            painter.setFont(theme.font(11, 500))
            below = self.height + (STRIP + 2 if self.has_strip else 0)
            painter.drawText(QRectF(0, below + 2, self.width, 16), Qt.AlignRight | Qt.AlignVCenter, 'the graph gives this  ↵')
        if self.has_strip:
            self._paint_strip(painter)
        painter.setOpacity(1.0)

    def _output_room(self):
        return max(QFontMetricsF(theme.mono(10)).horizontalAdvance(o) for o in self.outputs) + 16

    def _paint_heard(self, painter, body):
        painter.setPen(Qt.NoPen)
        painter.setBrush(theme.color(theme.MINT))
        for i, tall in enumerate((6, 14, 22, 12, 18, 8)):
            painter.drawRoundedRect(QRectF(16 + i * 5, body.center().y() - tall / 2, 3, tall), 1.5, 1.5)
        painter.setPen(theme.color(theme.INK))
        painter.setFont(theme.font(14, 600))
        painter.drawText(QPointF(54, 25), 'heard')
        painter.setPen(theme.color(theme.MUTED))
        painter.setFont(theme.font(11))
        painter.drawText(QPointF(54, 40), 'what you said')

    def _paint_pins(self, painter, stripe):
        hot = self.canvas.hot_pin if self.canvas.hot_node is self else None
        for output, pin in self.out_pins():
            lit = hot == ('out', output)
            painter.setPen(QPen(theme.color(theme.GROUND), 2))
            painter.setBrush(theme.color(theme.INK if lit else stripe))
            painter.drawEllipse(pin, PIN + (1.5 if lit else 0), PIN + (1.5 if lit else 0))
            if len(self.outputs) > 1:
                painter.setPen(theme.color(theme.GOLD if self.kind == 'decide' else theme.MUTED))
                painter.setFont(theme.mono(10))
                painter.drawText(QRectF(0, pin.y() - 9, self.width - 11, 18), Qt.AlignRight | Qt.AlignVCenter, output)
        if not self.is_heard and not self.badge:
            target = self.canvas.wiring_target is self
            painter.setPen(QPen(theme.color(theme.MINT if target else theme.WIRE), 1.6))
            painter.setBrush(theme.color(theme.MINT if target else theme.GROUND))
            painter.drawEllipse(self.in_point(), PIN - 1, PIN - 1)

    def _paint_strip(self, painter):
        strip = QRectF(6, self.height + 2, self.strip_width, STRIP - 4)
        painter.setPen(Qt.NoPen)
        painter.setBrush(theme.color('#0d1117'))
        painter.drawRoundedRect(strip, 7, 7)
        mark = theme.STATES.get(self.state, theme.FAINT)
        painter.setBrush(theme.color(mark))
        painter.drawEllipse(QPointF(strip.left() + 11, strip.center().y()), 3, 3)
        note = {'running': 'working…', 'skipped': 'not reached', 'cancelled': 'cancelled'}.get(
            self.state, envelope_line(self.value))
        if self.runs > 1:
            note = f'×{self.runs}  {note}'
        took = (f'{self.seconds:.2f} s' if self.state in ('done', 'nothing', 'failed') and not self.is_heard
                and self.seconds >= 0.01 else '')
        painter.setFont(theme.mono(11))
        metrics = QFontMetricsF(theme.mono(11))
        painter.setPen(theme.color(theme.FAINT))
        painter.drawText(strip.adjusted(0, 0, -8, 0), Qt.AlignRight | Qt.AlignVCenter, took)
        just = self.value is not None and self.value.is_just and self.state not in ('running', 'cancelled')
        painter.setPen(theme.color(theme.INK if just else mark))
        room = strip.width() - 30 - metrics.horizontalAdvance(took)
        painter.drawText(strip.adjusted(21, 0, 0, 0), Qt.AlignLeft | Qt.AlignVCenter,
                         metrics.elidedText(note, Qt.ElideRight, room))

    # A run.

    def set_state(self, state, value=None, seconds=None):
        had = self.has_strip
        self.state = state
        if value is not None:
            self.value = value
        if seconds is not None:
            self.seconds = seconds
        if had != self.has_strip:
            self.prepareGeometryChange()
        self.update()

    def clear_run(self):
        self.prepareGeometryChange()
        self.state, self.value, self.runs, self.seconds = 'waiting', None, 0, 0.0
        self.update()


class EdgeItem(QGraphicsPathItem):
    def __init__(self, canvas, source, output, target):
        super().__init__()
        self.canvas, self.source, self.output, self.target = canvas, source, output, target
        self.state, self.dot = 'idle', None
        self.setZValue(1)
        self.setFlag(QGraphicsItem.ItemIsSelectable, target is not None)
        self.end = QPointF()
        if source is not None:
            source.edges.append(self)
        if target is not None:
            target.edges.append(self)
        self.follow()

    @property
    def key(self):
        return (self.source.name, self.output, self.target.name)

    def follow(self, end=None):
        """Draw the line again between its two pins, or to `end` while it is being dragged."""
        start = self.source.mapToScene(self.source.out_point(self.output))
        self.end = (end or start) if self.target is None else self.target.mapToScene(self.target.in_point())
        reach = max(40.0, abs(self.end.x() - start.x()) * 0.5)
        path = QPainterPath(start)
        path.cubicTo(start + QPointF(reach, 0), self.end - QPointF(reach, 0), self.end)
        self.setPath(path)

    def shape(self):
        stroker = QPainterPathStroker()
        stroker.setWidth(12)
        shape = stroker.createStroke(self.path())
        if self.target is not None:
            shape.addEllipse(self.middle(), PLUS + 2, PLUS + 2)
        return shape

    def boundingRect(self):
        return self.path().boundingRect().adjusted(-PLUS - 3, -PLUS - 3, PLUS + 3, PLUS + 3)

    def middle(self):
        return self.path().pointAtPercent(0.5)

    def offers_plus(self):
        """Whether the plus that puts a node into this edge is shown: under the pointer, and on the
        only edge of a graph, where putting something in between is nearly always what comes next."""
        canvas = self.canvas
        return self.target is not None and not canvas.stale and (canvas.hot_edge is self or len(canvas.edges) == 1)

    def on_plus(self, point):
        """Whether a point of the scene is on the plus."""
        away = point - self.middle()
        return self.offers_plus() and away.x() ** 2 + away.y() ** 2 <= (PLUS + 2) ** 2

    def paint(self, painter, option, widget=None):
        painter.setRenderHint(QPainter.Antialiasing)
        shade, width, style = {
            'idle': (theme.WIRE, 1.8, Qt.SolidLine), 'carried': (theme.MINT, 2.2, Qt.SolidLine),
            'empty': (theme.FAINT, 1.4, Qt.DashLine), 'dragging': (theme.SKY, 1.8, Qt.DashLine),
        }[self.state]
        if self.isSelected():
            shade, width = theme.INK, 2.4
        painter.setPen(QPen(theme.color(shade), width, style, Qt.RoundCap))
        painter.setBrush(Qt.NoBrush)
        painter.drawPath(self.path())
        if self.target is not None and not self.target.badge:
            painter.setPen(Qt.NoPen)
            painter.setBrush(theme.color(shade))
            tip = self.end - QPointF(PIN - 1, 0)
            painter.drawPolygon([tip, tip + QPointF(-7, -4.5), tip + QPointF(-7, 4.5)])
        if self.dot is not None:
            painter.setPen(Qt.NoPen)
            painter.setBrush(theme.color(theme.INK))
            painter.drawEllipse(self.path().pointAtPercent(self.dot), 4.5, 4.5)
        elif self.offers_plus():
            middle, hot = self.middle(), self.canvas.hot_edge is self
            painter.setPen(QPen(theme.color(theme.MINT if hot else theme.WIRE), 1.4))
            painter.setBrush(theme.color(theme.GROUND))
            painter.drawEllipse(middle, PLUS, PLUS)
            painter.setPen(QPen(theme.color(theme.MINT if hot else theme.MUTED), 1.6, Qt.SolidLine, Qt.RoundCap))
            painter.drawLine(middle - QPointF(PLUS - 4.5, 0), middle + QPointF(PLUS - 4.5, 0))
            painter.drawLine(middle - QPointF(0, PLUS - 4.5), middle + QPointF(0, PLUS - 4.5))

    def carry(self):
        """An envelope went along this edge: color it and let a dot travel over it once."""
        self.state = 'carried'
        travel = QVariantAnimation(self.canvas)
        travel.setDuration(380)
        travel.setStartValue(0.0)
        travel.setEndValue(1.0)
        travel.valueChanged.connect(self._dot_at)
        travel.finished.connect(lambda: self._dot_at(None))
        travel.start(QVariantAnimation.DeleteWhenStopped)
        self.update()

    def _dot_at(self, where):
        self.dot = where
        try:
            self.update()
        except RuntimeError:  # The canvas was drawn again while the dot was on its way.
            pass


def auto_layout(specs, layout):
    """A position for every node: the one it has, or a column by how far it is from `heard`."""
    left, top = layout.get('heard', (40, 140))
    places = {'heard': (left, top)}
    depth, columns = {'heard': 0}, {}
    for spec in specs:
        depth[spec.name] = 1 + max((depth.get(source, 0) for source, _ in spec.inputs), default=0)
        columns.setdefault(depth[spec.name], []).append(spec.name)
    for spec in specs:   # A row of nodes lies on one line with `heard`, and a column is centred on it.
        column = columns[depth[spec.name]]
        row = column.index(spec.name) - (len(column) - 1) / 2
        places[spec.name] = layout.get(spec.name, (left - 40 + depth[spec.name] * 240, round(top + row * 110)))
    return places


class Canvas(QGraphicsView):
    selected = Signal(object)            # ('node', name), ('edge', (source, output, target)) or None
    moved = Signal(dict)                 # {name: (x, y)}
    connect_wanted = Signal(str, object, str)
    add_wanted = Signal(QPointF, object, object)   # where, and the node and output to wire it from
    remove_wanted = Signal(list, list)   # names of nodes, keys of edges
    open_wanted = Signal(str)
    gate_wanted = Signal(str, object)    # name, and where on the screen to show the choice
    menu_wanted = Signal(object, object)  # what was clicked, and where on the screen
    insert_wanted = Signal(object)       # the key of an edge to put a new node into
    rename_wanted = Signal(str)

    def __init__(self):
        super().__init__()
        self.setScene(QGraphicsScene(self))
        self.setRenderHints(QPainter.Antialiasing | QPainter.TextAntialiasing)
        self.setDragMode(QGraphicsView.RubberBandDrag)
        self.setViewportUpdateMode(QGraphicsView.FullViewportUpdate)
        self.setTransformationAnchor(QGraphicsView.AnchorUnderMouse)
        self.setFrameShape(QGraphicsView.NoFrame)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setStyleSheet('border:0;')
        self.nodes, self.edges = {}, []
        self.phase, self.hint = 0.0, ''
        self.stale = False   # The source has a mistake: what is drawn is the last graph that could be read.
        self.foot = 'Click + to insert   ·   Right-click for actions   ·   Ctrl+wheel to zoom   ·   Ctrl+0 to fit'
        self.hot_node = self.hot_pin = self.hot_edge = self.wiring = self.wiring_target = None
        self._drag_from = None
        self._pulse = QTimer(self)
        self._pulse.setInterval(40)
        self._pulse.timeout.connect(self._beat)
        self.scene().selectionChanged.connect(self._selection_changed)
        self.setMouseTracking(True)

    # Drawing a document.

    def show_graph(self, document, keep_view=True):
        """Draw the graph of the document again, keeping what was selected."""
        chosen, before = self.selection(), set(self.nodes)
        self.scene().blockSignals(True)
        self.scene().clear()
        self.nodes, self.edges, self.hot_edge = {}, [], None
        specs = document.specs if document else []
        places = auto_layout(specs, document.layout if document else {})
        if document is not None and document.graph is not None:
            self._place(NodeItem(self, 'heard'), places['heard'])
            for spec in specs:
                placed = document.placed(spec.name)
                node = placed.node if placed else None
                # What a graph gives when it is a node in another is its last node, unless one is chosen.
                # Only a chosen one is marked: under the last node the mark reads as "this is pasted".
                item = NodeItem(self, spec.name, spec.text, node.kind if node else 'python',
                                node.outputs if node else (), len(spec.inputs), spec.gate,
                                spec.name == document.result and spec is not specs[-1], self._tip(node))
                self._place(item, places[spec.name])
            for spec in specs:
                for source, output in spec.inputs:
                    if source in self.nodes:
                        edge = EdgeItem(self, self.nodes[source], output, self.nodes[spec.name])
                        self.scene().addItem(edge)
                        self.edges.append(edge)
        self.scene().blockSignals(False)
        self._fit_scene()
        self.select(chosen)
        if not keep_view:
            self.center_on_graph()
        elif set(self.nodes) - before:
            self.keep_in_view()
        self.viewport().update()

    def _tip(self, node):
        if node is None:
            return ''
        about = theme.KINDS.get(node.kind, ('', ''))[1]
        return f'{node.signature}\n{node.shape}  ·  {about}\n\n{node.__doc__ or ""}'.strip()

    def _place(self, item, place):
        self.scene().addItem(item)
        item.setPos(*place)
        self.nodes[item.name] = item

    def _fit_scene(self):
        bounds = self.scene().itemsBoundingRect()
        self.scene().setSceneRect(bounds.adjusted(-600, -400, 600, 400) if not bounds.isNull()
                                  else QRectF(-600, -400, 1800, 1200))

    def center_on_graph(self, at_most=1.0):
        """Show the whole graph, made smaller if it has to be, but never too small to read."""
        bounds = self.scene().itemsBoundingRect()
        if bounds.isNull():
            return
        self.resetTransform()
        viewport = self.viewport().rect()
        side = 10 if viewport.width() < 600 else 30
        room = viewport.adjusted(side, 30, -side, -50)
        scale = min(at_most, room.width() / max(bounds.width(), 1), room.height() / max(bounds.height(), 1))
        self.scale(max(scale, 0.5), max(scale, 0.5))
        self.centerOn(bounds.center())

    def resizeEvent(self, event):
        """A graph that was all in view stays all in view, as when the source first appears beside the canvas."""
        before = event.oldSize()
        whole = before.isValid() and self.mapToScene(QRect(QPoint(0, 0), before)).boundingRect().contains(
            self.scene().itemsBoundingRect())
        super().resizeEvent(event)
        if whole:
            self.center_on_graph(max(1.0, self.transform().m11()))

    def keep_in_view(self):
        """After a node was added: if part of the graph left the view, show all of it again."""
        seen = self.mapToScene(self.viewport().rect()).boundingRect()
        if not seen.contains(self.scene().itemsBoundingRect()):
            self.center_on_graph(self.transform().m11())

    def drawBackground(self, painter, rect):
        painter.fillRect(rect, theme.color(theme.GROUND))
        step = 20
        left, top = int(rect.left() // step) * step, int(rect.top() // step) * step
        painter.setPen(Qt.NoPen)
        for x in range(left, int(rect.right()) + step, step):
            for y in range(top, int(rect.bottom()) + step, step):
                strong = x % 100 == 0 and y % 100 == 0
                painter.setBrush(theme.color('#2a3443' if strong else '#1c232e'))
                painter.drawRect(QRectF(x - 1, y - 1, 2, 2))

    def drawForeground(self, painter, rect):
        painter.save()
        painter.resetTransform()
        area = self.viewport().rect()
        if self.stale:
            painter.fillRect(area, theme.color(theme.GROUND, 185))
        if self.hint:
            painter.setPen(theme.color(theme.MUTED))
            painter.setFont(theme.font(15))
            painter.drawText(area.adjusted(40, 40, -40, -40), Qt.AlignCenter | Qt.TextWordWrap, self.hint)
        elif self.nodes and not self.stale:
            painter.setPen(theme.color(theme.MUTED))
            painter.setFont(theme.font(12))
            room = area.adjusted(14, 0, -14, -9)
            hint = self.foot
            if painter.fontMetrics().horizontalAdvance(hint) > room.width():
                hint = '+ Insert   ·   Right-click for actions   ·   Ctrl+0 to fit'
            painter.drawText(room, Qt.AlignLeft | Qt.AlignBottom, hint)
        painter.restore()

    def set_stale(self, stale):
        if stale != self.stale:
            self.stale = stale
            if stale:
                self.scene().clearSelection()
            self.viewport().update()

    # Selection.

    def selection(self):
        nodes = [item.name for item in self.scene().selectedItems() if isinstance(item, NodeItem)]
        edges = [item.key for item in self.scene().selectedItems() if isinstance(item, EdgeItem)]
        return nodes, edges

    def select(self, chosen):
        nodes, edges = chosen
        for name in nodes:
            if name in self.nodes:
                self.nodes[name].setSelected(True)
        for edge in self.edges:
            if edge.key in edges:
                edge.setSelected(True)
        self._selection_changed()

    def select_node(self, name):
        self.scene().clearSelection()
        if name in self.nodes:
            self.nodes[name].setSelected(True)
            self.ensureVisible(self.nodes[name], 60, 60)

    def _selection_changed(self):
        nodes, edges = self.selection()
        if len(nodes) == 1 and not edges:
            self.selected.emit(('node', nodes[0]))
        elif len(edges) == 1 and not nodes:
            self.selected.emit(('edge', edges[0]))
        else:
            self.selected.emit(None)

    # A run, as it happens.

    def clear_run(self):
        for item in self.nodes.values():
            item.clear_run()
        for edge in self.edges:
            edge.state = 'idle'
            edge.update()

    def show_event(self, event):
        """Show one thing that happened in the run on the canvas."""
        item = self.nodes.get('heard' if event.kind == 'heard' else event.name)
        if event.kind == 'finish':
            for edge in self.edges:
                if edge.state == 'idle':
                    edge.state = 'empty'
                    edge.update()
            return
        if item is None:
            return
        if event.kind == 'heard':
            item.set_state('done' if event.envelope.is_just else 'nothing', event.envelope)
            self._carry(item, event.envelope)
        elif event.kind == 'start':
            item.runs += 1
            item.set_state('running')
            self._pulse.start()
        elif event.kind == 'done':
            envelope = event.envelope
            better = envelope.is_just or item.value is None or not item.value.is_just
            state = 'failed' if envelope.failed else 'done' if envelope.is_just or (
                item.value is not None and item.value.is_just) else 'nothing'
            item.set_state(state, envelope if better else None, envelope.took)
            self._carry(item, envelope)
        elif event.kind == 'skip':
            item.set_state('skipped')
        elif event.kind == 'cancel':
            item.set_state('cancelled')

    def _carry(self, item, envelope):
        if not envelope.is_just:
            return
        for edge in self.edges:
            if edge.source is item and (edge.output is None or edge.output in envelope.route):
                edge.carry()

    def show_take(self, take):
        """Show a finished run all at once, without the animation."""
        self.clear_run()
        if 'heard' in self.nodes:
            self.nodes['heard'].set_state('done' if take.heard.is_just else 'nothing', take.heard)
        for name, step in take.steps.items():
            item = self.nodes.get(name)
            if item is None:
                continue
            item.runs = step.runs
            best = next((o for o in step.outputs if o.is_just), step.outputs[-1] if step.outputs else None)
            item.set_state(step.state, best, step.seconds)
        for edge in self.edges:
            source = take.heard if edge.source.is_heard else None
            outputs = [source] if source else take.steps[edge.source.name].outputs if edge.source.name in take.steps else []
            went = any(o.is_just and (edge.output is None or edge.output in o.route) for o in outputs)
            edge.state = 'carried' if went else 'empty'
            edge.update()

    def _beat(self):
        self.phase = (self.phase + 0.04) % 1.0
        running = [item for item in self.nodes.values() if item.state == 'running']
        for item in running:
            item.update()
        if not running:
            self._pulse.stop()

    # The mouse and the keys.

    def _node_at(self, position):
        for item in self.items(position):
            if isinstance(item, NodeItem):
                return item
        return None

    def _edge_at(self, position):
        return next((item for item in self.items(position) if isinstance(item, EdgeItem) and item.target is not None), None)

    def mousePressEvent(self, event):
        if self.stale:
            return
        if event.button() == Qt.MiddleButton:
            self.setDragMode(QGraphicsView.ScrollHandDrag)
            fake = type(event)(event.type(), event.position(), event.globalPosition(), Qt.LeftButton,
                               Qt.LeftButton, event.modifiers())
            return super().mousePressEvent(fake)
        node = self._node_at(event.position().toPoint()) if event.button() == Qt.LeftButton else None
        if node is not None:
            part = node.part_at(node.mapFromScene(self.mapToScene(event.position().toPoint())))
            if part and part[0] == 'out':
                self.wiring = EdgeItem(self, node, part[1], None)
                self.wiring.state = 'dragging'
                self.wiring.follow(self.mapToScene(event.position().toPoint()))
                self.scene().addItem(self.wiring)
                return
            if part == ('gate',):
                self.gate_wanted.emit(node.name, event.globalPosition().toPoint())
                return
            self._drag_from = {item.name: item.pos() for item in self.nodes.values()}
        elif event.button() == Qt.LeftButton:
            edge = self._edge_at(event.position().toPoint())
            if edge is not None and edge.on_plus(self.mapToScene(event.position().toPoint())):
                return self.insert_wanted.emit(edge.key)
        super().mousePressEvent(event)

    def mouseMoveEvent(self, event):
        scene_point = self.mapToScene(event.position().toPoint())
        node = self._node_at(event.position().toPoint())
        if self.wiring is not None:
            self.wiring.follow(scene_point)
            target = node if node is not None and node is not self.wiring.source and not node.is_heard else None
            if target is not self.wiring_target:
                self.wiring_target = target
                self.viewport().update()
            return
        part = node.part_at(node.mapFromScene(scene_point)) if node is not None else None
        edge = self._edge_at(event.position().toPoint()) if node is None and not event.buttons() else None
        if (node, part, edge) != (self.hot_node, self.hot_pin, self.hot_edge):
            self.hot_node, self.hot_pin, self.hot_edge = node, part, edge
            self.viewport().update()
        self.viewport().setCursor(Qt.CrossCursor if part and part[0] == 'out' else
                                  Qt.PointingHandCursor if part or (edge is not None and edge.on_plus(scene_point))
                                  else Qt.ArrowCursor)
        super().mouseMoveEvent(event)

    def mouseReleaseEvent(self, event):
        if self.wiring is not None:
            source, output, target = self.wiring.source, self.wiring.output, self.wiring_target
            source.edges.remove(self.wiring)
            self.scene().removeItem(self.wiring)
            self.wiring = self.wiring_target = None
            self.viewport().update()
            if target is not None:
                self.connect_wanted.emit(source.name, output, target.name)
            elif self._node_at(event.position().toPoint()) is None:
                self.add_wanted.emit(self.mapToScene(event.position().toPoint()), source.name, output)
            return
        super().mouseReleaseEvent(event)
        if self.dragMode() == QGraphicsView.ScrollHandDrag:
            self.setDragMode(QGraphicsView.RubberBandDrag)
        if self._drag_from is not None:
            moved = {name: (item.pos().x(), item.pos().y()) for name, item in self.nodes.items()
                     if name in self._drag_from and item.pos() != self._drag_from[name]}
            self._drag_from = None
            if moved:
                self._fit_scene()
                self.moved.emit(moved)

    def mouseDoubleClickEvent(self, event):
        if self.stale:
            return
        node = self._node_at(event.position().toPoint())
        edge = next((item for item in self.items(event.position().toPoint()) if isinstance(item, EdgeItem)), None)
        if node is not None:
            if not node.is_heard:
                self.open_wanted.emit(node.name)
        elif edge is not None:
            self.insert_wanted.emit(edge.key)
        else:
            self.add_wanted.emit(self.mapToScene(event.position().toPoint()), None, None)

    def contextMenuEvent(self, event):
        if self.stale:
            return
        node = self._node_at(event.pos())
        edge = next((item for item in self.items(event.pos()) if isinstance(item, EdgeItem)), None)
        if node is not None:
            self.select_node(node.name)
            self.menu_wanted.emit(('node', node.name), event.globalPos())
        elif edge is not None:
            self.scene().clearSelection()
            edge.setSelected(True)
            self.menu_wanted.emit(('edge', edge.key), event.globalPos())
        else:
            self.menu_wanted.emit(('canvas', self.mapToScene(event.pos())), event.globalPos())

    def wheelEvent(self, event):
        if event.modifiers() & Qt.ControlModifier:
            factor = 1.12 if event.angleDelta().y() > 0 else 1 / 1.12
            now = self.transform().m11()
            if 0.35 <= now * factor <= 2.0:
                self.scale(factor, factor)
        else:
            super().wheelEvent(event)

    def keyPressEvent(self, event):
        if self.stale:
            return super().keyPressEvent(event)
        nodes, edges = self.selection()
        key = event.key()
        if key in (Qt.Key_Delete, Qt.Key_Backspace) and (nodes or edges):
            self.remove_wanted.emit(nodes, edges)
        elif key in (Qt.Key_A, Qt.Key_Tab) and not event.modifiers() & (Qt.ControlModifier | Qt.AltModifier):
            if len(edges) == 1 and not nodes:
                self.insert_wanted.emit(edges[0])
            else:
                self.add_after_selection()
        elif key == Qt.Key_F2 and len(nodes) == 1 and nodes[0] != 'heard':
            self.rename_wanted.emit(nodes[0])
        elif key in (Qt.Key_Return, Qt.Key_Enter) and len(nodes) == 1 and nodes[0] != 'heard':
            self.open_wanted.emit(nodes[0])
        elif key == Qt.Key_Escape:
            self.scene().clearSelection()
        elif key == Qt.Key_0 and event.modifiers() & Qt.ControlModifier:
            self.center_on_graph()
        else:
            super().keyPressEvent(event)

    def place_after_selection(self):
        """Where a new node would go, and what would feed it: to the right of the selected node and
        wired from it, or in the middle of the view with nothing leading in."""
        nodes, _ = self.selection()
        if len(nodes) != 1:
            return self.mapToScene(self.viewport().rect().center()), None, None
        item = self.nodes[nodes[0]]
        left = item.pos().x() + item.width + 60
        below = max((other.pos().y() + other.height + 50 for other in self.nodes.values()
                     if abs(other.pos().x() - left) < 120 and abs(other.pos().y() - item.pos().y()) < 400),
                    default=item.pos().y())
        output = item.outputs[0] if len(item.outputs) > 1 else None
        return QPointF(left, below + 30), item.name, output

    def add_after_selection(self):
        self.add_wanted.emit(*self.place_after_selection())

    def room_in(self, key):
        """Where a node put into the edge `key` goes, under the name '', and where the nodes behind it
        move to so that it has room: {name: (x, y)}."""
        edge = next(edge for edge in self.edges if edge.key == key)
        source, target = edge.source, edge.target
        left = source.pos().x() + source.width
        gap = target.pos().x() - target.badge - left
        places = {}
        if 0 <= gap < 290:   # A card and some air on both sides.
            shift = math.ceil((290 - gap) / GRID) * GRID
            behind, todo = set(), [target]
            while todo:
                item = todo.pop()
                if item.name not in behind:
                    behind.add(item.name)
                    todo += [other.target for other in self.edges if other.source is item]
            places = {name: (self.nodes[name].pos().x() + shift, self.nodes[name].pos().y()) for name in behind}
        middle = (source.pos().y() + source.height / 2 + target.pos().y() + target.height / 2) / 2
        x = left + 50 if gap >= 0 else (source.pos().x() + target.pos().x()) / 2
        places[''] = (round(x / GRID) * GRID, round((middle - 28) / GRID) * GRID)
        return places
