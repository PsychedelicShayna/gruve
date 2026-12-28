"""How one node looks: its title, its inputs and outputs, and what the last run gave."""
from collections import namedtuple

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFontMetricsF, QPainterPath, QPen

from .look import CARD, CARD_LIT, FAINT, GOLD, INK, LINE, MINT, MUTED, RED, SKY, VIOLET, font, mono

# What a node is, for its color: 'input', 'function', 'graph', 'effect', 'expression', 'choice', 'return' or
# 'unknown'. `ports` are its inputs from ports.py, and `tip` explains it. `problem` is why it cannot work, or ''.
Look = namedtuple("Look", "kind title ports tip problem", defaults=("", ""))
# What a run gave. `state` is 'value', 'nothing', 'failed', 'cancelled', 'idle' or 'running'. `parts` has the
# value of each wire of a tuple.
Result = namedtuple("Result", "state text parts", defaults=("", None))

ACCENTS = {"input": INK, "function": MINT, "graph": VIOLET, "effect": GOLD, "expression": SKY, "choice": SKY,
           "return": MUTED, "unknown": MUTED}
STATES = {"value": INK, "nothing": MUTED, "failed": RED, "cancelled": FAINT, "idle": FAINT, "running": GOLD}
HEAD, ROW, NARROWEST, WIDEST, SIDE = 32, 21, 128, 320, 14
REACH = 11  # How far from the middle of a port it can still be hit.


def shorten(text, metrics, width):
    return metrics.elidedText(" ".join(text.split()), Qt.ElideRight, width)


class Card:
    """The geometry and the drawing of one node. Places count from its top left corner."""

    def __init__(self, node, look, result=None, sources=()):
        """`sources` says for each input what the wire is called that ends there."""
        self.node, self.look, self.sources = node, look, sources
        self.result = None if look.problem else result  # What it gave before does not count any more.
        self.title_font = mono(12) if look.kind == "expression" else font(13, 600)
        self.small, self.code = font(12), mono(11)
        self.rows = [self._describe_port(port) for port in look.ports]
        self.names = [name for name in node.names if name != "_"] if node.kind != "input" else []
        self.lines = self._describe_result()
        self._measure()

    def _describe_port(self, port):
        """(port, its name, what is set, whether nothing ends there)."""
        argument = self.node.arguments[port.argument] if port.argument is not None else None
        is_setting = argument is not None and argument.node is None
        title = port.name.partition("#")[0]
        if not port.parameter and argument is not None:
            title = "" if is_setting else self.sources[port.argument]
        value = argument.text if is_setting else ""
        default = port.parameter and port.parameter.default
        if argument is None and default and not default.startswith("_"):  # Such a name says nothing out here.
            value = default
        return port, title, value, argument is None

    def _describe_result(self):
        if self.look.problem:
            return [("", self.look.problem, "failed")]
        if not self.result:
            return []
        state, text, parts = self.result
        if state == "value" and parts:
            return [(f"{name}: ", "nothing" if value is None else value, "nothing" if value is None else "value")
                    for name, value in parts.items()]
        words = {"nothing": "nothing", "cancelled": "stopped", "idle": "not needed", "running": "…"}
        return [("", text if state in ("value", "failed") else words[state], state)]

    def _measure(self):
        title, small, code = QFontMetricsF(self.title_font), QFontMetricsF(self.small), QFontMetricsF(self.code)
        right = [small.horizontalAdvance(name) + 16 for name in self.names]
        is_pill = self.look.kind in ("input", "return")
        widths = [title.horizontalAdvance(" ".join(self.look.title.split())) + (38 if not is_pill else 24)
                  + (right[0] if right else 0)]
        for number, (_, name, value, _) in enumerate(self.rows):
            beside = right[number + 1] if number + 1 < len(right) else 0
            said = code.horizontalAdvance(value) + 24 if value else 0
            widths.append(24 + small.horizontalAdvance(name) + said + beside)
        if self.look.problem:
            widths.append(code.horizontalAdvance(self.look.problem) + 2 * SIDE)
        # What a run gave is cut off to fit, so that the graph stays where it is when words run through it.
        self.width = min(max(*widths, NARROWEST if not is_pill else 100), WIDEST)
        count = max(len(self.rows), len(self.names) - 1)
        self.foot = HEAD + count * ROW + (6 if count else 0)
        self.height = self.foot + (len(self.lines) * 17 + 9 if self.lines else 0)
        self.ins = {row[0].name: QPointF(0, HEAD + number * ROW + ROW / 2) for number, row in enumerate(self.rows)}
        self.outs = {}
        if self.look.kind != "return":
            slots = range(len(self.node.names)) if self.node.unpacks else [None]
            for number, slot in enumerate(slots):
                y = HEAD / 2 if not number else HEAD + (number - 1) * ROW + ROW / 2
                self.outs[slot] = QPointF(self.width, y)

    # Drawing ------------------------------------------------------------------------------

    def draw(self, painter, *, is_selected=False, is_hovered=False, wired=(), taken=(), result_opacity=1):
        """Draw at the painter's origin. `wired` are the names of inputs with a wire, `taken` the used outputs."""
        problem = self.look.problem
        accent = QColor(RED if problem else ACCENTS[self.look.kind])
        frame = QRectF(0, 0, self.width, self.height)
        edge = QColor(MINT if is_selected else RED if problem else "#506179" if is_hovered else LINE)
        painter.setPen(QPen(edge, 2 if is_selected else 1.2))
        painter.setBrush(QColor(CARD_LIT if is_selected else CARD))
        painter.drawRoundedRect(frame, 9, 9)
        if self.look.kind == "graph":  # Something is inside.
            painter.setBrush(Qt.NoBrush)
            painter.setPen(QPen(QColor(VIOLET), 1, Qt.DotLine))
            painter.drawRoundedRect(frame.adjusted(4, 4, -4, -4), 6, 6)
        self._draw_head(painter, accent)
        for number, row in enumerate(self.rows):
            self._draw_row(painter, HEAD + number * ROW, *row, row[0].name in wired)
        self._draw_outputs(painter, accent, taken)
        if self.lines:
            painter.setOpacity(painter.opacity() * (1 if problem else result_opacity))
            self._draw_result(painter)

    def _draw_head(self, painter, accent):
        is_pill = self.look.kind in ("input", "return")
        left = 12 if is_pill else 26
        if not is_pill:
            painter.setPen(Qt.NoPen)
            painter.setBrush(accent)
            painter.drawPath(self._make_mark(QPointF(15, HEAD / 2)))
        painter.setFont(self.title_font)
        painter.setPen(accent if is_pill or self.look.problem else QColor(INK))
        right = QFontMetricsF(self.small).horizontalAdvance(self.names[0]) + 20 if self.names else 8
        room = self.width - left - right
        painter.drawText(QRectF(left, 0, room, HEAD), Qt.AlignVCenter,
                         shorten(self.look.title, QFontMetricsF(self.title_font), room))

    def _make_mark(self, middle):
        """A dot for a function, an arrow for an effect, a square for a graph, a rhombus for what is only text."""
        path, x, y = QPainterPath(), middle.x(), middle.y()
        if self.look.kind == "effect":
            path.moveTo(x - 4, y - 5)
            path.lineTo(x + 5, y)
            path.lineTo(x - 4, y + 5)
        elif self.look.kind == "graph":
            path.addRoundedRect(QRectF(x - 4.5, y - 4.5, 9, 9), 2, 2)
        elif self.look.kind in ("expression", "choice"):
            for dx, dy in ((0, -5.5), (5.5, 0), (0, 5.5), (-5.5, 0)):
                (path.lineTo if path.elementCount() else path.moveTo)(x + dx, y + dy)
        else:
            path.addEllipse(middle, 4.2, 4.2)
        path.closeSubpath()
        return path

    def _draw_row(self, painter, top, port, title, value, is_open, is_wired):
        middle = QPointF(0, top + ROW / 2)
        color = QColor(GOLD if port.is_needed else SKY if is_wired else FAINT)
        painter.setPen(QPen(color, 1.6))
        painter.setBrush(color if is_wired else QColor(CARD))
        painter.drawEllipse(middle, 4.4, 4.4)
        metrics, code = QFontMetricsF(self.small), QFontMetricsF(self.code)
        painter.setFont(self.small)
        painter.setPen(QColor(GOLD if port.is_needed else MUTED if not is_open else FAINT))
        room = self.width - 24
        shown = shorten(title, metrics, room)
        painter.drawText(QRectF(12, top, room, ROW), Qt.AlignVCenter, shown)
        if value:
            left = 12 + (metrics.horizontalAdvance(f"{shown} ") if shown else 0)
            painter.setFont(self.code)
            painter.setPen(QColor(INK if not is_open else FAINT))
            said = f"= {value}" if shown else value
            painter.drawText(QRectF(left, top, self.width - left - 10, ROW), Qt.AlignVCenter,
                             shorten(said, code, self.width - left - 10))

    def _draw_outputs(self, painter, accent, taken):
        painter.setFont(self.small)
        width = QFontMetricsF(self.small)
        names = [name for name in self.node.names] if self.names else []
        for number, (slot, place) in enumerate(self.outs.items()):
            color = QColor(accent if slot in taken else FAINT)
            painter.setPen(QPen(color, 1.6))
            painter.setBrush(color if slot in taken else QColor(CARD))
            painter.drawEllipse(place, 4.4, 4.4)
            if number < len(names) and names[number] != "_":
                painter.setPen(QColor(MUTED))
                room = width.horizontalAdvance(names[number]) + 2
                painter.drawText(QRectF(self.width - room - 10, place.y() - ROW / 2, room, ROW),
                                 Qt.AlignVCenter | Qt.AlignRight, names[number])

    def _draw_result(self, painter):
        painter.setPen(QPen(QColor(LINE), 1))
        painter.drawLine(QPointF(8, self.foot), QPointF(self.width - 8, self.foot))
        metrics = QFontMetricsF(self.code)
        for number, (name, text, state) in enumerate(self.lines):
            top, left = self.foot + 4 + number * 17, SIDE
            painter.setFont(self.code)
            if name:
                painter.setPen(QColor(FAINT))
                painter.drawText(QRectF(left, top, self.width, 17), Qt.AlignVCenter, name)
                left += metrics.horizontalAdvance(name)
            painter.setPen(QColor(STATES[state]))
            painter.drawText(QRectF(left, top, self.width - left - 6, 17), Qt.AlignVCenter,
                             shorten(text, metrics, self.width - left - 6) or "(empty)")

    def describe_result(self):
        """The text at the foot of the node, as it is shown."""
        return "\n".join(name + " ".join(text.split()) for name, text, _ in self.lines)
