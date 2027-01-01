"""The canvas of the visual editor: nodes with typed sockets, and wires that only go where they fit.

A wire can be dragged, or picked up with one click and put down with another, so the button never
has to be held. While a wire is in the hand, the sockets that take it light up and the others fade.
The canvas changes nothing itself. It says what was asked, and the editor answers with a new graph.
"""
from __future__ import annotations

from html import escape
import keyword
import re

from PySide6.QtCore import QPoint, QPointF, QRectF, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFontMetricsF, QPainter, QPainterPath, QPainterPathStroker, QPen
from PySide6.QtWidgets import (
    QApplication, QFrame, QGraphicsItem, QGraphicsPathItem, QGraphicsScene, QGraphicsView, QLabel,
)

from ...nodes import types
from ...nodes.graph import BACK, INTO, Link, accepts
from ...nodes.spec import INPUT, MISSING, NodeProblem, humane
from .graph_canvas import zoom
from .theme import FACE, GLYPHS, GOLD, INK, MINT, MUTED, RED, SKY, VIOLET, box, font, label

ORANGE, PINK, GREY = "#ffb482", "#ff9ecb", "#a5b3c7"
HEAD, ROW, LINE_HEIGHT, PAD = 34, 34, 19, 9
LEAST, MOST = 170, 330
NEAR = 15  # How close to a socket the pointer has to be, in pixels on the screen.
GROUPS = {"Values": SKY, "Text": MINT, "Logic": PINK, "Lists": VIOLET, "Dictionaries": GOLD, "Files": "#8fd3ff",
          "JSON": "#8fd3ff", "Conversation": VIOLET, "Models": ORANGE, "Numbers": SKY, "Time": "#9fe0dc",
          "Output": MINT, "Code": GREY, "Mine": "#f2c6ff"}


def tint(kind):
    """One color per kind of value, the same on sockets, wires and in the sidebar."""
    try:
        head = types.certain(str(kind)).split("[")[0].split(" |")[0].strip()
    except ValueError:
        head = "Any"
    return {"str": MINT, "list": VIOLET, "dict": GOLD, "int": SKY, "float": SKY, "bool": PINK}.get(
        head, GREY if head == "Any" or len(head) == 1 else ORANGE)


def colored(source, limit=0):
    """Source as rich text. Long source is cut, and says so."""
    lines = source.splitlines()
    more = len(lines) - limit if limit and len(lines) > limit else 0
    text = "\n".join(lines[:limit] if more else lines)
    out, last = [], 0
    for found in re.finditer(r'("""[\s\S]*?"""|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\')|(#[^\n]*)|(\b[A-Za-z_]\w*\b)|(\|\*?\??\*?>|->)', text):
        out.append(escape(text[last:found.start()]))
        word = escape(found[0])
        color = "#a9e3c4" if found[1] else "#7f90a6" if found[2] else SKY if found[4] or keyword.iskeyword(found[0]) else \
            "#ffd9a0" if text[found.end():found.end() + 1] == "(" else ""
        out.append(f'<span style="color:{color}">{word}</span>' if color else word)
        last = found.end()
    out.append(escape(text[last:]))
    tail = f'<br><span style="color:{MUTED}">… {more} more lines</span>' if more else ""
    return f'<pre style="margin:0; white-space:pre-wrap; font-family:\'{FACE}\'">{"".join(out)}{tail}</pre>'


def words(value):
    """A choice as people read it."""
    if value is None:
        return "not set"
    text = value.name if hasattr(value, "name") and str(value.value).isupper() else str(getattr(value, "value", value))
    known = {"ctrl-v": "Ctrl+V", "ctrl-shift-v": "Ctrl+Shift+V", "type": "Type it out", "ANTHROPIC": "Anthropic", "OPENAI": "OpenAI",
             "OPENAI_CHAT": "OpenAI chat", "OPENROUTER": "OpenRouter", "OPENROUTER_RESPONSES": "OpenRouter responses", "XAI": "xAI",
             "CODEX": "Codex", "NEOPROXY": "NeoProxy", "xhigh": "Extra high"}
    return known.get(text, humane(text) if text.islower() or "_" in text else text)


def brief(value, limit=34):
    """A value in a few characters."""
    if value is None:
        return "nothing"
    text = words(value) if hasattr(value, "value") else value if isinstance(value, str) else str(value)
    text = " ".join(str(text).split())
    return text if len(text) <= limit else text[:limit - 1] + "…"


def curve(start, end):
    path = QPainterPath(start)
    reach = max(44.0, abs(end.x() - start.x()) * .5) if end.x() > start.x() else 90 + abs(end.y() - start.y()) * .1
    path.cubicTo(start + QPointF(reach, 0), end - QPointF(reach, 0), end)
    return path


class Plug:
    """A socket as it is drawn: where it is, what it is called and what goes through it."""
    __slots__ = ("key", "label", "type", "at", "out", "property", "optional", "wired", "kept", "bad")

    def __init__(self, key, label, type, at, out, *, property=False, optional=False, wired=False, kept=False, bad=False):
        self.key, self.label, self.type, self.at, self.out = key, label, type, at, out
        self.property, self.optional, self.wired, self.kept, self.bad = property, optional, wired, kept, bad


class NodeItem(QGraphicsItem):
    def __init__(self, view, name):
        super().__init__()
        self.view, self.name = view, name
        self.setFlag(QGraphicsItem.ItemIsSelectable)
        self.setZValue(2)
        graph, specs, typing = view.graph, view.specs, view.typing
        self.notes, self.count = [], 0
        if name == INTO:
            self.title, self.shade, self.glyph = "Input", MINT, GLYPHS["input"]
        elif name == BACK:
            self.title, self.shade, self.glyph = "Return", MINT, GLYPHS["enter"]
        else:
            node = graph.names[name]
            spec = specs.get(node.type)
            self.title = spec.title if spec else node.type
            self.shade = GROUPS.get(spec.group, GREY) if spec else RED
            self.glyph = GLYPHS["graph"] if spec and spec.flow is not None else GLYPHS["function"]
            for item in spec.fields if spec else ():
                if item.name in node.values:
                    self.notes.append((item.name, brief(node.values[item.name])))
                elif item.kind == "file" and item.name not in node.dynamic and item.default not in (MISSING, None):
                    self.notes.append((item.name, brief(item.default)))
        ins = graph.sockets(name, specs) if name in (INTO, BACK) or specs.get(graph.names[name].type) else ()
        outs = graph.outputs(name, specs) if name in (INTO, BACK) or specs.get(graph.names[name].type) else ()
        if name not in (INTO, BACK) and len(self.notes) == 1 and self.notes[0][0] == "value":
            self.notes = [("", self.notes[0][1])]
        self.notes = self.notes[:4]
        small, plain = QFontMetricsF(font(10)), QFontMetricsF(font(12, 500))
        wide = lambda text, kind: min(150, max(plain.horizontalAdvance(text), small.horizontalAdvance(kind))) + 16
        kinds_in = [typing.takes.get((name, s.key), s.type) for s in ins]
        kinds_out = [typing.carries.get(Link(name, o.key), o.type) for o in outs]
        left = max((wide(s.label, k) for s, k in zip(ins, kinds_in)), default=0)
        right = max((wide(o.key, k) for o, k in zip(outs, kinds_out)), default=0)
        head = QFontMetricsF(font(13, 650)).horizontalAdvance(self.title) + 48
        self.own = "" if name in (INTO, BACK) else name
        head += min(90, small.horizontalAdvance(self.own)) + 14 if self.own else 0
        self.width = max(LEAST, min(MOST, max(left + right + 14, head)))
        self.left = left
        rows = max(len(ins), len(outs))
        self.height = HEAD + rows * ROW + (len(self.notes) * LINE_HEIGHT + 8 if self.notes else 0) + 6
        self.plugs = []
        for index, (socket, kind) in enumerate(zip(ins, kinds_in)):
            self.plugs.append(Plug(socket.key, socket.label, kind, QPointF(0, HEAD + ROW * (index + .5)), False,
                                   property=socket.property, optional=socket.optional, wired=socket.link is not None,
                                   bad=(name, socket.key) in typing.problems))
        for index, (out, kind) in enumerate(zip(outs, kinds_out)):
            self.plugs.append(Plug(out.key, out.key, kind, QPointF(self.width, HEAD + ROW * (index + .5)), True, kept=bool(out.kept)))
        self.setToolTip("")

    def boundingRect(self):
        return QRectF(-10, -20, self.width + 20, self.height + 30)

    def shape(self):
        path = QPainterPath()
        path.addRoundedRect(QRectF(0, 0, self.width, self.height), 10, 10)
        return path

    def plug(self, key, out):
        return next((p for p in self.plugs if p.key == key and p.out == out), None)

    def paint(self, p, *_):
        view, state = self.view, self.view.states.get(self.name, {})
        body = QRectF(0, 0, self.width, self.height)
        p.setRenderHint(QPainter.Antialiasing)
        trouble = any(box == self.name for box, _ in view.typing.problems)
        status = state.get("state")
        edge = {"running": SKY, "done": "#5fb99b", "error": RED, "skipped": "#5d6b7e"}.get(status, "#3b4a60")
        if self.isSelected():
            edge = "#e8f2ff"
        p.setBrush(QColor("#1c2430"))
        p.setPen(QPen(QColor(edge), 2.2 if self.isSelected() or status in ("running", "error") else 1.3))
        p.drawRoundedRect(body, 10, 10)
        p.save()
        p.setClipRect(QRectF(0, 0, self.width, HEAD))
        head = QColor(self.shade)
        head.setAlpha(44)
        p.setBrush(head)
        p.setPen(Qt.NoPen)
        p.drawRoundedRect(body.adjusted(1, 1, -1, -1), 9, 9)
        p.restore()
        p.setPen(QColor(self.shade))
        p.setFont(font(13))
        p.drawText(QRectF(11, 0, 20, HEAD), Qt.AlignVCenter, self.glyph)
        p.setPen(QColor(INK))
        p.setFont(font(13, 650))
        name = p.fontMetrics().horizontalAdvance(self.title)
        p.drawText(QRectF(33, 0, self.width - 42, HEAD), Qt.AlignVCenter, self.title)
        if self.own:
            p.setFont(font(10))
            p.setPen(QColor(MUTED))
            room = self.width - 33 - name - 24
            p.drawText(QRectF(self.width - 11 - room, 1, room, HEAD), Qt.AlignVCenter | Qt.AlignRight,
                       p.fontMetrics().elidedText(self.own, Qt.ElideMiddle, int(room)))
        for plug in self.plugs:
            self.paint_plug(p, plug)
        y = HEAD + max(sum(not g.out for g in self.plugs), sum(g.out for g in self.plugs)) * ROW + 4
        p.setFont(font(11))
        for key, text in self.notes:
            p.setPen(QColor("#7f90a6"))
            start = 12.0
            if key:
                p.drawText(QRectF(start, y, self.width, LINE_HEIGHT), Qt.AlignVCenter, key)
                start += p.fontMetrics().horizontalAdvance(key) + 8
            p.setPen(QColor("#d5e0ee"))
            p.drawText(QRectF(start, y, self.width - start - 10, LINE_HEIGHT), Qt.AlignVCenter,
                       p.fontMetrics().elidedText(text, Qt.ElideRight, int(self.width - start - 10)))
            y += LINE_HEIGHT
        words = {"done": f"{state.get('duration', 0)} ms", "running": "running…", "skipped": "did not run", "error": "failed",
                 "stopped": "stopped"}.get(status, "")
        if words or trouble:
            p.setFont(font(10, 600))
            p.setPen(QColor(RED if trouble or status == "error" else SKY if status == "running" else MINT if status == "done" else MUTED))
            p.drawText(QRectF(4, -17, self.width - 8, 15), Qt.AlignVCenter | Qt.AlignLeft, words or "not finished")

    def paint_plug(self, p, plug):
        lead = self.view.fitting
        color = QColor(RED if plug.bad and plug.wired else tint(plug.type))
        faded = lead is not None and (self.name, plug.key, plug.out) not in lead
        lit = lead is not None and not faded
        if faded:
            color.setAlpha(50)
        size = 8.5 if lit else 6.0
        if self.view.near == (self.name, plug.key, plug.out):
            size += 2.5
        if lit:
            glow = QColor(color)
            glow.setAlpha(60)
            p.setPen(Qt.NoPen)
            p.setBrush(glow)
            p.drawEllipse(plug.at, size + 5, size + 5)
        p.setPen(QPen(color, 2, Qt.DotLine if plug.optional and not plug.wired else Qt.SolidLine))
        p.setBrush(color if plug.wired or plug.out else QColor("#141a23"))
        if plug.property:  # A property that is set to input has a square socket.
            p.drawRoundedRect(QRectF(plug.at.x() - size, plug.at.y() - size, size * 2, size * 2), 2.5, 2.5)
        else:
            p.drawEllipse(plug.at, size, size)
        room = min(150.0, self.width - 24 if not (self.left and plug.out) else self.width - self.left - 14)
        area = QRectF(13, plug.at.y() - 15, room, 16) if not plug.out else QRectF(self.width - 13 - room, plug.at.y() - 15, room, 16)
        side = Qt.AlignRight if plug.out else Qt.AlignLeft
        p.setFont(font(12, 500))
        p.setPen(QColor("#5f6d80" if faded else MUTED if plug.kept else INK))
        p.drawText(area, side | Qt.AlignVCenter, p.fontMetrics().elidedText(("↳ " if plug.kept else "") + plug.label, Qt.ElideRight, int(room)))
        p.setFont(font(10))
        shade = QColor(color)
        shade.setAlpha(60 if faded else 190)
        p.setPen(shade)
        p.drawText(area.translated(0, 14), side | Qt.AlignVCenter, p.fontMetrics().elidedText(plug.type, Qt.ElideRight, int(room)))


class WireItem(QGraphicsPathItem):
    def __init__(self, view, link, target, key):
        super().__init__()
        self.view, self.link, self.target, self.key = view, link, target, key
        self.setFlag(QGraphicsItem.ItemIsSelectable)
        self.setZValue(1)
        self.follow()

    def follow(self):
        start, end = self.view.items_by.get(self.link.box), self.view.items_by.get(self.target)
        if not start or not end:
            return
        a, b = start.plug(self.link.port, True), end.plug(self.key, False)
        if a and b:
            self.setPath(curve(start.pos() + a.at, end.pos() + b.at))

    def shape(self):
        stroke = QPainterPathStroker()
        stroke.setWidth(14)
        return stroke.createStroke(self.path())

    def paint(self, p, *_):
        view = self.view
        bad = (self.target, self.key) in view.typing.problems
        color = QColor(RED if bad else tint(view.typing.carries.get(self.link, "Any")))
        if view.fitting is not None:
            color.setAlpha(70)
        style = Qt.DashLine if (self.target, self.key) in view.typing.maybe else Qt.SolidLine
        p.setRenderHint(QPainter.Antialiasing)
        if self.isSelected():
            p.setPen(QPen(QColor("#e8f2ff"), 6))
            p.drawPath(self.path())
        p.setPen(QPen(color, 2.6, style))
        p.drawPath(self.path())


class Preview(QFrame):
    """What a node is, in a card beside it. It takes no clicks and opens nothing."""

    def __init__(self, parent):
        super().__init__(parent)
        self.setObjectName("preview")
        self.setStyleSheet("QFrame#preview {background:#111822; border:1px solid #4a5b73; border-radius:9px;}")
        self.setAttribute(Qt.WA_TransparentForMouseEvents)
        column = box(self, vertical=True, gap=6, margin=(13, 10, 13, 11))
        self.title, self.line = label("", 13, INK, 700), label("", 11, SKY, wrap=True)
        self.doc, self.code = label("", 12, "#c3cfdd", wrap=True), QLabel()
        self.code.setTextFormat(Qt.RichText)
        self.code.setFont(font(11))
        self.code.setStyleSheet("background:transparent; color:#dbe5f1")
        self.code.setWordWrap(True)
        self.last = label("", 11, GOLD, wrap=True)
        for widget in (self.title, self.line, self.doc, self.code, self.last):
            column.addWidget(widget)
        self.setFixedWidth(430)
        self.about = None
        self.hide()

    def tell(self, title, signature, doc="", source="", last=""):
        for widget, text in ((self.title, title), (self.line, signature), (self.doc, doc), (self.last, last)):
            widget.setText(text)
            widget.setVisible(bool(text))
        self.code.setText(colored(source, 18) if source else "")
        self.code.setVisible(bool(source))

    def beside(self, area):
        """Next to this rectangle of the parent, on the side where there is room."""
        self.layout().activate()
        height = min(self.parentWidget().height() - 12, max(self.layout().heightForWidth(self.width()), 40))
        self.setFixedHeight(height)
        whole = self.parentWidget().rect()
        x = area.right() + 14
        if x + self.width() > whole.right():
            x = area.left() - 14 - self.width()
        y = area.top()
        if x < whole.left():
            x = max(6, min(area.left(), whole.right() - self.width() - 6))
            y = area.bottom() + 12 if area.bottom() + 12 + height < whole.bottom() else area.top() - 12 - height
        self.move(int(max(6, x)), int(max(6, min(y, whole.bottom() - height - 6))))
        self.show()
        self.raise_()


def about_spec(spec, values=None):
    """What a card says about a kind of node."""
    return spec.title, f"{spec.id}: {spec.signature}", spec.doc, spec.source


class Canvas(QGraphicsView):
    picked = Signal()                          # Another selection.
    touched = Signal()                         # The hand clicked or dragged a node or a wire.
    moved = Signal(dict)                       # Nodes were dragged: {name: (x, y)}
    connected = Signal(object, str, str)       # A link (or None) for a socket of a node.
    rewired = Signal(object, object)           # A wire pulled out of one socket and put into another.
    wished = Signal(object, object, object)    # A wire dropped on nothing: the lead, the scene point, the place on the widget.
    asked = Signal(str, object, object, object)  # A menu: for "canvas", "node", "wire" or "plug", what, where, scene point.
    entered = Signal(str)                      # Double click on a node.
    adding = Signal(object, object)            # Double click on nothing: the scene point and the place.
    pressed_key = Signal(str)
    said = Signal(str, str)                    # A sentence for the message line, with its color.

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setScene(QGraphicsScene(self))
        self.graph = self.specs = self.typing = None
        self.items_by, self.wires, self.places, self.states, self.values = {}, [], {}, {}, {}
        self.fitting = self.near = self.lead = self.act = None
        self.snap = None
        self.ghost = None
        self.setFrameShape(QFrame.NoFrame)
        self.setRenderHint(QPainter.Antialiasing)
        self.setTransformationAnchor(QGraphicsView.NoAnchor)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setViewportUpdateMode(QGraphicsView.FullViewportUpdate)
        self.setMouseTracking(True)
        self.viewport().setMouseTracking(True)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setAccessibleName("Graph")
        self.setSceneRect(-20000, -20000, 40000, 40000)
        self.setStyleSheet("background:#131922; border:0")
        self.scene().selectionChanged.connect(self.picked)
        self.card = Preview(self)
        self.wait = QTimer(self, singleShot=True, interval=420)
        self.wait.timeout.connect(self.hovered)
        self.over = None
        self.hint = label("", 12, INK, 500)
        self.hint.setParent(self)
        self.hint.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.hint.hide()

    # Drawing ---------------------------------------------------------------------------------

    def drawBackground(self, p, rect):
        p.fillRect(rect, QColor("#131922"))
        if self.transform().m11() < .45:
            return
        p.setPen(QPen(QColor("#26303e"), 1.6))
        step = 24
        for x in range(int(rect.left()) // step * step, int(rect.right()) + step, step):
            for y in range(int(rect.top()) // step * step, int(rect.bottom()) + step, step):
                p.drawPoint(x, y)

    def display(self, graph, specs, typing, places, selected=()):
        """Draw this graph. The view stays where it is."""
        self.drop()
        self.graph, self.specs, self.typing = graph, specs, typing
        chosen = set(selected)
        scene = self.scene()
        scene.blockSignals(True)
        scene.clear()
        self.items_by, self.wires, self.ghost = {}, [], None
        names = [INTO, *(b.name for b in graph.boxes), *([BACK] if graph.results is not None else [])]
        for name in names:
            item = self.items_by[name] = NodeItem(self, name)
            item.setPos(*places.get(name, (0, 0)))
            scene.addItem(item)
            item.setSelected(name in chosen)
        for link, target, key in graph.links():
            if isinstance(key, int):
                key = graph.sockets(target, specs)[key].key if graph.names[target].type in specs else ""
            wire = WireItem(self, link, target, key)
            self.wires.append(wire)
            scene.addItem(wire)
            wire.setSelected((target, key) in chosen)
        scene.blockSignals(False)
        self.viewport().update()

    def selected(self):
        """Names of nodes, and (node, socket) for a wire."""
        return [item.name if isinstance(item, NodeItem) else (item.target, item.key) for item in self.scene().selectedItems()]

    def choose(self, *names):
        self.scene().blockSignals(True)
        for name, item in self.items_by.items():
            item.setSelected(name in names)
        for wire in self.wires:
            wire.setSelected((wire.target, wire.key) in names)
        self.scene().blockSignals(False)
        self.picked.emit()
        self.viewport().update()

    def fit(self, most=1.0):
        area = QRectF()
        for item in self.items_by.values():
            area |= QRectF(item.pos(), item.boundingRect().size())
        if area.isNull() or self.viewport().width() < 50:
            return
        area.adjust(-50, -50, 50, 50)
        scale = min(most, self.viewport().width() / area.width(), self.viewport().height() / area.height())
        self.resetTransform()
        self.scale(scale, scale)
        self.centerOn(area.center())

    def screen_of(self, item):
        return self.mapFromScene(item.sceneBoundingRect()).boundingRect()

    # Finding ---------------------------------------------------------------------------------

    def plug_at(self, pos):
        point, reach = self.mapToScene(pos), NEAR / max(self.transform().m11(), .3)
        best, found = reach, None
        for name, item in self.items_by.items():
            for plug in item.plugs:
                away = point - (item.pos() + plug.at)
                distance = (away.x() ** 2 + away.y() ** 2) ** .5
                if distance < best:
                    best, found = distance, (name, plug.key, plug.out)
        return found

    def item_at(self, pos):
        found = [item for item in self.items(pos) if isinstance(item, (NodeItem, WireItem))]
        return next((item for item in found if isinstance(item, NodeItem)), found[0] if found else None)

    def plug_of(self, where):
        name, key, out = where
        return self.items_by[name].plug(key, out)

    # A wire in the hand ----------------------------------------------------------------------

    def take(self, where, *, pulled=None):
        """Pick up a wire at a socket. `pulled` is the socket it was taken out of."""
        name, key, out = where
        self.lead = where
        self.pulled = pulled
        self.fitting, self.verdicts = {where}, {}
        for other, item in self.items_by.items():
            for plug in item.plugs:
                if plug.out == out or other == name:
                    continue
                link, target, socket = (Link(name, key), other, plug.key) if out else (Link(other, plug.key), name, key)
                fit, why = accepts(self.graph, link, target, socket, self.specs)
                self.verdicts[other, plug.key, plug.out] = fit, why
                if fit:
                    self.fitting.add((other, plug.key, plug.out))
        self.ghost = QGraphicsPathItem()
        self.ghost.setPen(QPen(QColor(tint(self.plug_of(where).type)), 3, Qt.SolidLine, Qt.RoundCap))
        self.ghost.setZValue(5)
        self.scene().addItem(self.ghost)
        self.card.hide()
        self.viewport().setCursor(Qt.CrossCursor)
        self.viewport().update()

    def drop(self):
        if self.ghost is not None:
            self.scene().removeItem(self.ghost)
        self.ghost = self.lead = self.fitting = self.near = self.snap = None
        self.hint.hide()
        self.viewport().unsetCursor()
        self.viewport().update()

    def aim(self, pos):
        """Move the loose end, and say what would happen here."""
        name, key, out = self.lead
        start = self.items_by[name].pos() + self.plug_of(self.lead).at
        near = self.plug_at(pos)
        self.snap, words, color = None, "", MUTED
        if near is None and isinstance(item := self.item_at(pos), NodeItem) and item.name != name:
            # Anywhere on a node will do. The first free socket that fits takes the wire.
            fits = [(item.name, g.key, g.out) for g in item.plugs if (item.name, g.key, g.out) in self.fitting and g.out != out]
            free = [w for w in fits if not self.plug_of(w).wired]
            near = (free or fits or [None])[0]
            if item.name == BACK and out and not free:  # Return takes any number of wires. One more makes an output.
                self.near, self.snap = None, (BACK, "+", False)
                self.ghost.setPath(curve(start, self.mapToScene(pos)))
                self.say("Adds an output", MINT, pos)
                self.viewport().update()
                return
            if near is None:
                blocked = [self.verdicts[w] for g in item.plugs if (w := (item.name, g.key, g.out)) in self.verdicts]
                words, color = (blocked[0][1] if blocked else "Nothing goes in here."), RED
        end = self.mapToScene(pos)
        if near and near != self.lead:
            if near in self.fitting:
                self.snap = near
                end = self.items_by[near[0]].pos() + self.plug_of(near).at
                maybe = self.verdicts[near][0] is types.Fit.MAYBE
                words, color = self.plug_of(near).type + (" · does not run when nothing arrives" if maybe else ""), MINT
            elif near in self.verdicts:
                words, color = self.verdicts[near][1], RED
            else:
                words, color = "Both are outputs." if out else "Both are inputs.", RED
        self.near = near
        self.ghost.setPath(curve(start, end) if out else curve(end, start))
        self.say(words, color, pos)
        self.viewport().update()

    def say(self, words, color, pos):
        self.hint.setVisible(bool(words))
        if words:
            self.hint.setText(words)
            self.hint.setStyleSheet(f"background:#111822; color:{color}; border:1px solid {color}; border-radius:7px; padding:5px 9px")
            wide = self.hint.fontMetrics().horizontalAdvance(words) + 26
            self.hint.setWordWrap(wide > 420)
            self.hint.setFixedWidth(min(wide, 420))
            self.hint.setFixedHeight(self.hint.heightForWidth(420) if wide > 420 else self.hint.fontMetrics().height() + 14)
            x = min(pos.x() + 18, self.width() - self.hint.width() - 6)
            self.hint.move(max(6, x), min(pos.y() + 20, self.height() - self.hint.height() - 6))
            self.hint.raise_()

    def land(self, pos):
        """Put the loose end down."""
        self.aim(pos)
        lead, snap, pulled, near = self.lead, self.snap, self.pulled, self.near
        words = self.hint.text() if not self.hint.isHidden() else ""
        point = self.mapToScene(pos)
        blank = near is None and not isinstance(self.item_at(pos), NodeItem)
        self.drop()
        if snap:
            source, sink = (lead, snap) if lead[2] else (snap, lead)
            link = Link(source[0], source[1])
            if pulled and pulled != (sink[0], sink[1]):
                self.rewired.emit(pulled, (link, sink[0], sink[1]))
            else:
                self.connected.emit(link, sink[0], sink[1])
        elif near is None and blank:
            if pulled:
                self.connected.emit(None, *pulled)
            else:
                self.wished.emit(lead, point, pos)
        elif words:
            self.said.emit(words, RED)

    # Mouse -----------------------------------------------------------------------------------

    def mousePressEvent(self, event):
        self.setFocus()
        pos = event.position().toPoint()
        self.wait.stop()
        if self.lead:  # A wire that was picked up with a click is put down with this one.
            if event.button() == Qt.LeftButton:
                self.act = ("landing", pos)
            else:
                self.drop()
            return
        plug = self.plug_at(pos)
        item = self.item_at(pos)
        if event.button() == Qt.MiddleButton:
            self.act = ("pan", pos)
            self.viewport().setCursor(Qt.ClosedHandCursor)
        elif event.button() == Qt.LeftButton and plug:
            name, key, out = plug
            link = None if out else next((w.link for w in self.wires if (w.target, w.key) == (name, key)), None)
            self.act = ("plug", pos, plug, link)
        elif event.button() == Qt.LeftButton and item is not None:
            several = event.modifiers() & (Qt.ControlModifier | Qt.ShiftModifier)
            key = item.name if isinstance(item, NodeItem) else (item.target, item.key)
            if several:
                item.setSelected(not item.isSelected())
            elif not item.isSelected():
                self.choose(key)
            self.act = ("move", pos, {n: self.items_by[n].pos() for n in self.selected() if isinstance(n, str)}, False)
        elif event.button() == Qt.LeftButton:
            if event.modifiers() & Qt.ShiftModifier:
                self.act = ("band", pos, None)
            else:
                self.act = ("pan", pos)
        elif event.button() == Qt.RightButton:
            self.card.hide()

    def mouseMoveEvent(self, event):
        pos = event.position().toPoint()
        act = self.act
        if act and act[0] in ("plug", "move", "pan", "band") and not (event.buttons() & (Qt.LeftButton | Qt.MiddleButton)):
            self.act = act = None  # The release went somewhere else.
        if self.lead:
            self.aim(pos)
        elif act is None:
            self.look(pos)
        elif act[0] == "plug":
            if (pos - act[1]).manhattanLength() >= QApplication.startDragDistance() // 2:
                self.lift(act[2], act[3])
                self.act = ("carry", pos)
                self.aim(pos)
        elif act[0] == "pan":
            away = pos - act[1]
            if len(act) < 3 and away.manhattanLength() < 3:
                return
            self.card.hide()
            self.viewport().setCursor(Qt.ClosedHandCursor)
            for bar, delta in ((self.horizontalScrollBar(), away.x()), (self.verticalScrollBar(), away.y())):
                bar.setValue(bar.value() - delta)
            self.act = ("pan", pos, True)
        elif act[0] == "move":
            away = (pos - act[1])
            if not act[3] and away.manhattanLength() < 4:
                return
            self.card.hide()
            self.act = (*act[:3], True)
            shift = QPointF(away) / self.transform().m11()
            for name, start in act[2].items():
                self.items_by[name].setPos(start + shift)
            for wire in self.wires:
                if wire.target in act[2] or wire.link.box in act[2]:
                    wire.follow()
            self.viewport().update()
        elif act[0] == "band":
            band = act[2]
            if band is None:
                band = self.scene().addRect(QRectF(), QPen(QColor(SKY), 1), QColor(184, 202, 255, 30))
                band.setZValue(9)
                self.act = ("band", act[1], band)
            band.setRect(QRectF(self.mapToScene(act[1]), self.mapToScene(pos)).normalized())

    def lift(self, plug, link):
        """Start a wire here. A wire that is already in this input is taken out of it."""
        if link is not None:
            self.take((link.box, link.port, True), pulled=(plug[0], plug[1]))
        else:
            self.take(plug)

    def mouseReleaseEvent(self, event):
        pos, act = event.position().toPoint(), self.act
        self.act = None
        if act is None:
            return
        if act[0] == "plug":  # A click and no drag: the wire stays in the hand until the next click.
            self.lift(act[2], act[3])
            self.aim(pos)
        elif act[0] in ("carry", "landing"):
            if act[0] == "landing" and self.plug_at(pos) == self.lead:
                self.drop()
            else:
                self.land(pos)
        elif act[0] == "pan":
            self.viewport().unsetCursor()
            if len(act) < 3 and event.button() == Qt.LeftButton:
                self.card.hide()
                self.choose()
        elif act[0] == "move":
            self.touched.emit()
            if act[3]:
                self.moved.emit({name: (self.items_by[name].x(), self.items_by[name].y()) for name in act[2]})
            elif len(act[2]) == 1:
                self.preview(next(iter(act[2])))
        elif act[0] == "band" and act[2] is not None:
            area = act[2].rect()
            self.scene().removeItem(act[2])
            self.choose(*(name for name, item in self.items_by.items() if area.intersects(item.sceneBoundingRect())))

    def mouseDoubleClickEvent(self, event):
        if event.button() != Qt.LeftButton:
            return
        pos = event.position().toPoint()
        self.act = None
        self.wait.stop()
        self.card.hide()
        item = self.item_at(pos)
        if self.plug_at(pos):
            self.mousePressEvent(event)
        elif isinstance(item, NodeItem):
            self.entered.emit(item.name)
        elif item is None:
            self.adding.emit(self.mapToScene(pos), pos)

    def wheelEvent(self, event):
        zoom(self, event.position(), 1.12 ** (event.angleDelta().y() / 120), .2, 2.0)
        self.card.hide()
        if self.lead:  # The loose end of a wire stays at the mouse.
            self.aim(event.position().toPoint())
        event.accept()

    def contextMenuEvent(self, event):
        if self.lead:
            self.drop()
            return
        self.wait.stop()
        self.card.hide()
        pos = self.viewport().mapFromGlobal(event.globalPos())
        point, plug, item = self.mapToScene(pos), self.plug_at(pos), self.item_at(pos)
        if plug:
            self.asked.emit("plug", plug, event.globalPos(), point)
        elif isinstance(item, NodeItem):
            if not item.isSelected():
                self.choose(item.name)
            self.asked.emit("node", item.name, event.globalPos(), point)
        elif item is not None:
            self.choose((item.target, item.key))
            self.asked.emit("wire", (item.target, item.key), event.globalPos(), point)
        else:
            self.asked.emit("canvas", None, event.globalPos(), point)

    # The card --------------------------------------------------------------------------------

    def look(self, pos):
        plug, item = self.plug_at(pos), self.item_at(pos)
        over = plug or (item.name if isinstance(item, NodeItem) else (item.target, item.key, None) if item else None)
        if plug != self.near:
            self.near = plug
            self.viewport().update()
        self.viewport().setCursor(Qt.CrossCursor if plug else Qt.ArrowCursor)
        if over != self.over:
            self.over = over
            if self.card.about != over:
                self.card.hide()
            if over is None:
                self.wait.stop()
            else:
                self.wait.start()

    def hovered(self):
        if self.over is not None and self.lead is None and self.act is None and self.underMouse():
            self.preview(self.over)

    def leaveEvent(self, event):
        self.wait.stop()
        self.over = None
        self.card.hide()

    def result_of(self, link):
        return brief(self.values[link], 220) if link in self.values else None

    def preview(self, about):
        """Show the card for a node, a socket or a wire."""
        self.card.about = about
        if isinstance(about, tuple) and len(about) == 3 and about[2] is None:
            wire = next((w for w in self.wires if (w.target, w.key) == about[:2]), None)
            if wire is None:
                return
            last = self.result_of(wire.link)
            self.card.tell(f"{wire.link.box} → {wire.target}", self.typing.carries.get(wire.link, "Any"),
                           self.typing.problems.get(about[:2], ""), last=f"Last run: {last}" if last is not None else "")
            at = self.mapFromScene(wire.path().pointAtPercent(.5))
            self.card.beside(QRectF(at.x(), at.y(), 1, 1).toRect())
            return
        name = about[0] if isinstance(about, tuple) else about
        item = self.items_by.get(name)
        if item is None:
            return
        if isinstance(about, tuple):
            plug = self.plug_of(about)
            if plug is None:
                return
            last = self.result_of(Link(name, plug.key)) if plug.out else None
            problem = "" if plug.out else self.typing.problems.get((name, plug.key), "")
            help = "" if plug.out else next((s.help for s in self.graph.sockets(name, self.specs) if s.key == plug.key), "")
            said = " ".join(part for part in (help, problem) if part) or ("It passes on what came in." if plug.kept else "")
            self.card.tell(plug.label, plug.type, said, last=f"Last run: {last}" if last is not None else "")
            at = self.mapFromScene(item.pos() + plug.at)
            self.card.beside(QRectF(at.x() - 8, at.y() - 8, 16, 16).toRect())
            return
        if name == INTO:
            facts = ("Input", ", ".join(f"{q.name}: {q.type}" for q in self.graph.params), "What the graph is given.", "")
        elif name == BACK:
            facts = ("Return", ", ".join(r.name for r in self.graph.results), "What leaves here is an output of the node.", "")
        else:
            spec = self.specs.get(self.graph.names[name].type)
            facts = about_spec(spec) if spec else (name, "", self.typing.problems.get((name, ""), ""), "")
        state = self.states.get(name, {})
        last = "\n".join(f"{plug.key} = {self.result_of(Link(name, plug.key))}" for plug in item.plugs
                         if plug.out and Link(name, plug.key) in self.values)
        self.card.tell(*facts, last="\n".join(part for part in (state.get("reason", ""), last) if part))
        self.card.beside(self.screen_of(item))

    # Keys ------------------------------------------------------------------------------------

    def keyPressEvent(self, event):
        key, control = event.key(), event.modifiers() & Qt.ControlModifier
        names = {Qt.Key_Delete: "remove", Qt.Key_Backspace: "remove", Qt.Key_F: "fit", Qt.Key_Return: "enter", Qt.Key_Enter: "enter",
                 Qt.Key_F2: "rename", Qt.Key_Tab: "add", Qt.Key_Space: "add", Qt.Key_A: "add"}
        if key == Qt.Key_Escape and self.lead:
            self.drop()
        elif key == Qt.Key_Escape and self.card.isVisible():
            self.card.hide()
        elif control and key in (Qt.Key_A, Qt.Key_D, Qt.Key_C, Qt.Key_V):
            self.pressed_key.emit({Qt.Key_A: "all", Qt.Key_D: "duplicate", Qt.Key_C: "copy", Qt.Key_V: "paste"}[key])
        elif not control and key in names:
            self.pressed_key.emit(names[key])
        else:
            super().keyPressEvent(event)

    def event(self, event):
        if event.type() == event.Type.KeyPress and event.key() == Qt.Key_Tab:  # Tab would move the focus otherwise.
            self.keyPressEvent(event)
            return True
        return super().event(event)


def arrange(graph, specs, typing=None):
    """Places for every node, in columns from left to right, with wires as short as a simple rule gets them."""
    from ...nodes.graph import resolve
    probe = Canvas()
    probe.display(graph, specs, typing or resolve(graph, specs), {})
    sizes = {name: (item.width, item.height) for name, item in probe.items_by.items()}
    probe.deleteLater()
    feeds = {name: [] for name in sizes}
    for link, target, _ in graph.links():
        if link.box in sizes and target in sizes:
            feeds[target].append(link.box)
    depth = {INTO: 0}

    def deep(name):
        if name not in depth:
            depth[name] = 0  # Broken by a circle, which cannot be drawn anyway.
            depth[name] = max((deep(source) + 1 for source in feeds[name]), default=0)
        return depth[name]

    for name in sizes:
        deep(name)
    readers = {name: [t for t in sizes if name in feeds[t]] for name in sizes}
    for name in sorted(sizes, key=depth.get, reverse=True):  # What has no input stands right before what needs it.
        if not feeds[name] and readers[name] and name != INTO:
            depth[name] = max(0, min(depth[t] for t in readers[name]) - 1)
    columns = {}
    for name in sizes:
        columns.setdefault(depth[name], []).append(name)
    places, x = {}, 0.0
    middle = {}
    for level in sorted(columns):
        names = columns[level]
        names.sort(key=lambda n: sum(middle.get(s, 0) for s in feeds[n]) / len(feeds[n]) if feeds[n] else 0 if n == INTO else 1e6)
        height = sum(sizes[n][1] + 44 for n in names) - 44
        y = -height / 2
        for name in names:
            places[name] = (x, y)
            middle[name] = y + sizes[name][1] / 2
            y += sizes[name][1] + 44
        x += max(sizes[n][0] for n in names) + 84
    return places


__all__ = ["BACK", "INPUT", "INTO", "Canvas", "NodeItem", "NodeProblem", "Preview", "QPoint", "WireItem", "about_spec", "arrange", "brief",
           "colored", "tint", "words"]
