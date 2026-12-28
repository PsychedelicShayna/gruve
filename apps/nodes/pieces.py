"""What stands on the canvas: nodes, the two ends of a drawing, and the wires between them.

A piece only draws and says what is where. It changes nothing by itself.
"""
from dataclasses import dataclass, field
from typing import NamedTuple

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QLinearGradient, QPainter, QPainterPath, QPainterPathStroker
from PySide6.QtWidgets import QGraphicsItem

from . import look
from .arrange import arrange, find_lane

HEAD, ROW, MINI, NARROW, WIDE = 36, 24, 78, 168, 236
NAME, FLAG = 24, 48  # Room for the name above a card, and for what came out below it.
ENDED = {
    'let go': 'stopped, nobody needed it any more',
    'not needed': 'not needed',
    'not reached': 'nothing came this far',
    'nothing': 'passed nothing on',
    'unwired': 'waits for a wire',
}


@dataclass
class State:
    """What the last run did with one part."""
    phase: str = ''       # running, or how it ended
    text: str = ''        # what came out last
    took: float = 0.0
    out: str = ''
    outs: set = field(default_factory=set)
    count: int = 0
    facts: dict = field(default_factory=dict)
    act: str = ''
    began: float = 0.0
    is_real: bool = False


class Hit(NamedTuple):
    """What is under the pointer: output, input, rule, value, name, or body."""
    kind: str
    name: str = ''
    end: object = None


class Row(NamedTuple):
    kind: str       # input, value, output or more
    name: str
    text: str = ''
    end: object = None
    y: float = 0
    is_quiet: bool = False


class Piece(QGraphicsItem):
    """Something with a place, sockets and a name. `id` is '' for the way out."""

    def __init__(self, id):
        super().__init__()
        self.id, self.state, self.hot = id, State(), None
        self.is_picked = self.is_near = False
        self.width = self.height = 0
        self.setZValue(2)
        self.setAcceptHoverEvents(True)

    def rect(self):
        return QRectF(0, 0, self.width, self.height)

    def boundingRect(self):
        return QRectF(-14, -NAME - 26, self.width + 28, self.height + NAME + FLAG + 42)

    def shape(self):
        path = QPainterPath()
        path.addRect(self.rect().adjusted(-12, -NAME, 12, 4))
        return path

    def room(self):
        """How much space it needs when parts are arranged, as (width, height)."""
        return self.width, self.height + NAME + FLAG

    def hoverMoveEvent(self, event):
        hit = self.find(event.pos())
        if hit != self.hot:
            self.hot = hit
            self.update()

    def hoverLeaveEvent(self, event):
        self.hot = None
        self.update()

    def _draw_flag(self, painter, text, name=look.INK, note=''):
        """What came out, hanging below."""
        width = max(self.width, 170) if isinstance(self, Card) else max(128, self.width + 24)
        font = look.sans(13)
        lines = look.break_lines(text, font, width - 14, 2) if text else []
        painter.setPen(look.pen(name if name != look.INK else look.MINT, 2, .75))
        top = self.height + 9
        rows = len(lines) + bool(note)
        if not rows:
            return
        painter.drawLine(QPointF(4, top), QPointF(4, top + rows * 16 - 3))
        painter.setFont(font)
        painter.setPen(look.color(name))
        for row, line in enumerate(lines):
            painter.drawText(QPointF(13, top + 11 + row * 16), line)
        if note:
            painter.setFont(look.sans(12))
            painter.setPen(look.color(look.FAINT))
            painter.drawText(QPointF(13, top + 11 + len(lines) * 16), look.shorten(note, look.sans(12), width + 40))


class End(Piece):
    """Where the words come in, or where something comes out."""

    def __init__(self, id, sockets=(), title='', is_said=False):
        super().__init__(id)
        self.sockets, self.title, self.is_said = sockets, title, is_said
        self.is_way_out = id == ''
        self.rows = []
        if self.is_way_out:
            for socket in sockets or ():
                if len(socket.ends) > 1 or socket.rule:
                    self.rows += [Row('input', socket.name, str(end), end) for end in socket.ends]
                else:
                    self.rows.append(Row('input', socket.name, socket.name or str(socket.ends[0]), socket.ends[0]))
        self.rule = next((socket.rule or 'queue' for socket in sockets if len(socket.ends) > 1), '')
        self.width = max(112, look.width_of(title or id, look.mono(14, 500)) + (66 if not self.is_way_out else 44))
        self.height = 40 if len(self.rows) < 2 else 16 + ROW * len(self.rows)

    def input_point(self, name='', end=None):
        for place, row in enumerate(self.rows):
            if len(self.rows) > 1 and row.name == name and row.end == end:
                return QPointF(0, 8 + ROW * (place + .5))
        return QPointF(0, self.height / 2)

    def output_point(self, pin=''):
        return QPointF(self.width, self.height / 2)

    def find(self, point):
        if self.is_way_out and point.x() < 16:
            for row in self.rows:
                if abs(self.input_point(row.name, row.end).y() - point.y()) < ROW / 2:
                    return Hit('input', row.name, row.end)
            return Hit('input', '')
        if self.is_way_out and self.rule and point.x() > self.width - 70:
            return Hit('rule', '')
        if not self.is_way_out and point.x() > self.width - 18:
            return Hit('output', '')
        return Hit('body')

    def paint(self, painter, option, widget=None):
        painter.setRenderHint(QPainter.Antialiasing)
        is_used = bool(self.rows) or not self.is_way_out
        rect = self.rect()
        corner = min(20, self.height / 2)
        edge = look.SKY if self.is_picked else look.MINT if self.is_near else look.LINE
        painter.setPen(look.pen(edge, 2 if self.is_picked else 1.3, 1, Qt.SolidLine if is_used else Qt.DashLine))
        painter.setBrush(look.color(look.CARD if is_used else look.BACK, 1 if is_used else .7))
        painter.drawRoundedRect(rect, corner, corner)
        if self.is_way_out:
            if len(self.rows) > 1:
                painter.setFont(look.mono(12))
                for place, row in enumerate(self.rows):
                    y = 8 + ROW * (place + .5)
                    look.draw_ring(
                        painter, QPointF(0, y), look.MINT if row.text in self.state.outs else look.WIRE, filled=True
                    )
                    painter.setPen(look.color(look.MUTED))
                    painter.drawText(QPointF(14, y + 4), row.text)
                if self.rule:
                    painter.setPen(look.color(look.GOLD))
                    painter.drawText(
                        QRectF(self.width - 66, 0, 58, self.height), Qt.AlignVCenter | Qt.AlignRight, self.rule
                    )
            else:
                look.draw_ring(painter, QPointF(0, self.height / 2), look.MINT if self.state.text else look.WIRE,
                               filled=bool(self.rows))
                painter.setFont(look.sans(14, 500))
                painter.setPen(look.color(look.INK if is_used else look.FAINT))
                painter.drawText(rect.adjusted(18, 0, -8, 0), Qt.AlignVCenter, self.title)
        else:
            if self.is_said:
                look.draw_wave(painter, QRectF(16, self.height / 2 - 9, 28, 18))
            else:
                look.draw_glyph(painter, 'act', QRectF(18, self.height / 2 - 8, 16, 16), look.MINT)
            painter.setFont(look.mono(14, 500))
            painter.setPen(look.color(look.SKY))
            painter.drawText(rect.adjusted(52 if self.is_said else 44, 0, -10, 0), Qt.AlignVCenter, self.id)
            look.draw_ring(
                painter,
                self.output_point(),
                look.MINT if self.state.text or self.state.outs else look.WIRE,
                filled=True,
                size=6 if self.hot and self.hot.kind == 'output' else 5,
            )
        if self.state.text:
            self._draw_flag(painter, self.state.text)


class Card(Piece):
    """A node: a call of a function, with its inputs at the left and what it gives at the right."""

    def __init__(self, part, face, inner=None, problem=''):
        super().__init__(part.id)
        self.part, self.face, self.inner, self.problem = part, face, inner, problem
        self.outputs = face.outputs if face else ('',)
        self.is_act = face is not None and not self.outputs
        self.is_rule = face is not None and face.is_rule
        self.inner_states, self.mini = {}, None
        self.is_pretending = False  # In a rehearsal it gives an answer that a person wrote.
        self._lay_out()

    def _lay_out(self):
        face, part = self.face, self.part
        self.brackets = []  # (first y, last y, socket) for each place where wires meet
        rows, y = [], HEAD + 6
        names = (
            [*face.inputs, *([face.many] if face.many else [])] if face else [socket.name for socket in part.sockets]
        )
        settings = {setting.name: setting for setting in face.settings} if face else {}
        names += [socket.name for socket in part.sockets if socket.ends and socket.name not in names]
        for name in names:
            socket = part.socket(name)
            ends = socket.ends if socket else ()
            is_many = bool(face and name == face.many)
            if len(ends) > 1 or is_many and ends or socket and socket.rule and ends:
                begin = y
                for end in ends:
                    rows.append(Row('input', name, str(end), end, y))
                    y += ROW
                if is_many:
                    rows.append(Row('more', name, '', None, y))
                    y += ROW * .75
                else:
                    self.brackets.append((begin, y - ROW, socket))
            elif ends:
                rows.append(Row('input', name, name, ends[0], y))
                y += ROW
            elif socket and socket.value and name not in settings:
                rows.append(Row('input', name, f'{name}  {socket.value}', None, y))
                y += ROW
            else:
                rows.append(Row('input', name, name, None, y))
                y += ROW
        outs, out_y = [], HEAD + 6
        if self.outputs and self.outputs != ('',):
            for pin in self.outputs:
                outs.append(Row('output', pin, pin, None, out_y))
                out_y += ROW
        y = max(y, out_y)
        for name, setting in settings.items():
            socket = part.socket(name)
            if socket and socket.ends:
                continue
            rows.append(Row('value', name, socket.value if socket else setting.value, None, y, not socket))
            y += ROW
        self.rows, self.outs = rows, outs
        self.y_mini = y + 2
        if self.inner:
            y += MINI + 6
        title = look.width_of(part.calls, look.sans(16, 600)) + 58
        inputs = max((look.width_of(row.text, look.mono(12)) for row in rows if row.kind == 'input'), default=0)
        if self.brackets:
            inputs += 98
        values = max((look.width_of(show_value(row.text), look.mono(12)) + look.width_of(row.name, look.sans(12)) + 44
                      for row in rows if row.kind == 'value'), default=0)
        given = max((look.width_of(row.text, look.mono(12)) + 30 for row in outs), default=0)
        self.width = (
            round(min(WIDE + (52 if self.brackets else 0), max(NARROW, title, inputs + given + 34, values)) / 8) * 8
        )
        self.height = y + 8 if rows or outs else HEAD + 6

    # Where things are -------------------------------------------------------------------------

    def input_point(self, name, end=None):
        row = next((row for row in self.rows if row.kind in ('input', 'more') and row.name == name and (
            end is None and row.kind != 'input' or row.end == end)), None) or next(
            (row for row in self.rows if row.name == name), None)
        return QPointF(0, row.y + ROW / 2 if row else HEAD / 2)

    def output_point(self, pin=''):
        row = next((row for row in self.outs if row.name == pin), None)
        return QPointF(self.width, row.y + ROW / 2 if row else HEAD / 2)

    def _rule_rect(self, begin, last):
        return QRectF(self.width - 78 - (54 if self.outs else 0), (begin + last) / 2 + ROW / 2 - 11, 68, 22)

    def find(self, point):
        if self.outputs:
            for pin in (row.name for row in self.outs) if self.outs else ('',):
                spot = self.output_point(pin)
                if abs(point.x() - spot.x()) < 14 and abs(point.y() - spot.y()) < ROW / 2:
                    return Hit('output', pin)
        for begin, last, socket in self.brackets:
            if self._rule_rect(begin, last).adjusted(-4, -4, 4, 4).contains(point):
                return Hit('rule', socket.name)
        if point.y() < 0:
            return Hit('name')
        for row in self.rows:
            if row.y <= point.y() < row.y + ROW:
                if point.x() < 16:
                    return Hit('input', row.name, row.end)
                if row.kind == 'value' or row.kind == 'input' and row.end is None:
                    return Hit('value', row.name)
        if self.inner and self.y_mini <= point.y() <= self.y_mini + MINI:
            return Hit('inside')
        return Hit('body')

    # Drawing ----------------------------------------------------------------------------------

    def _edge(self):
        phase = self.state.phase
        if self.is_picked:
            return look.SKY, 2.2
        if self.is_near:
            return look.MINT, 2
        if self.problem or phase == 'failed':
            return look.RED, 1.6
        if phase == 'running':
            return look.MINT, 1.8
        return (look.GOLD if self.is_rule else look.LINE), 1.2

    def paint(self, painter, option, widget=None):
        painter.setRenderHint(QPainter.Antialiasing)
        scale = option.levelOfDetailFromTransform(painter.worldTransform())
        phase = self.state.phase
        if phase in ('let go', 'not needed', 'not reached', 'unwired') and not self.is_picked:
            painter.setOpacity(.55)
        rect, (edge, width) = self.rect(), self._edge()
        if phase == 'running':
            for grow in 9, 5:
                painter.setPen(Qt.NoPen)
                painter.setBrush(look.color(look.MINT, .055))
                painter.drawRoundedRect(rect.adjusted(-grow, -grow, grow, grow), 12 + grow, 12 + grow)
        fill = QLinearGradient(0, 0, 0, self.height)
        fill.setColorAt(0, look.color(look.CARD_TOP))
        fill.setColorAt(min(.99, HEAD / self.height), look.color(look.CARD))
        painter.setPen(look.pen(edge, width, .55 if self.is_rule and edge == look.GOLD else 1))
        painter.setBrush(fill)
        painter.drawRoundedRect(rect, 11, 11)
        if self.inner:  # A second edge and a notch: a circuit in a circuit.
            painter.setPen(look.pen(edge, 1, .5))
            painter.setBrush(Qt.NoBrush)
            painter.drawRoundedRect(rect.adjusted(-3.5, -3.5, 3.5, 3.5), 14, 14)
        if self.is_act:  # The far edge is closed. Nothing goes on from here, it has happened.
            painter.setPen(look.pen(look.MINT, 4, .9 if self.state.act else .4))
            painter.drawLine(QPointF(self.width, 13), QPointF(self.width, self.height - 13))
        if scale < .5:
            self._draw_far(painter)
        else:
            self._draw_near(painter)
        self._draw_sockets(painter)
        painter.setOpacity(1)
        if scale >= .38:
            self._draw_name(painter)
            self._draw_state(painter)

    def _draw_far(self, painter):
        """From far away only the name is left, large enough to read."""
        font = look.sans(26, 600)
        painter.setFont(font)
        painter.setPen(look.color(look.INK))
        painter.drawText(self.rect(), Qt.AlignCenter, look.shorten(self.part.calls, font, self.width - 20))

    def _draw_near(self, painter):
        kind = self.face.name if self.is_rule else 'circuit' if self.inner else 'act' if self.is_act else 'node'
        tone = look.RED if not self.face else look.GOLD if self.is_rule else look.MINT if self.is_act else look.MUTED
        look.draw_glyph(painter, kind, QRectF(13, HEAD / 2 - 8, 16, 16), tone)
        font = look.sans(16, 600)
        painter.setFont(font)
        painter.setPen(look.color(look.INK if self.face else look.RED))
        painter.drawText(QPointF(38, HEAD / 2 + 6), look.shorten(self.part.calls, font, self.width - 52))
        if self.rows or self.outs:
            painter.setPen(look.pen(look.LINE, 1, .6))
            painter.drawLine(QPointF(10, HEAD), QPointF(self.width - 10, HEAD))
        met = {socket.name for *_, socket in self.brackets}
        for row in self.rows:
            if row.kind == 'input':
                painter.setFont(look.mono(12))
                is_loose = row.end is None and not (self.part.socket(row.name) and self.part.socket(row.name).value)
                painter.setPen(look.color(look.GOLD if is_loose else look.MUTED))
                painter.drawText(
                    QPointF(16, row.y + 16),
                    look.shorten(row.text, look.mono(12), self.width - (112 if row.name in met else 30)),
                )
            elif row.kind == 'more':
                painter.setFont(look.sans(12))
                painter.setPen(look.color(look.FAINT))
                painter.drawText(QPointF(16, row.y + 15), 'another wire')
            elif row.kind == 'value':
                self._draw_value(painter, row)
        for row in self.outs:
            painter.setFont(look.mono(12))
            painter.setPen(look.color(look.INK if row.name in self.state.outs else look.MUTED))
            painter.drawText(QRectF(self.width - 120, row.y, 106, ROW), Qt.AlignVCenter | Qt.AlignRight, row.text)
        for begin, last, socket in self.brackets:
            self._draw_rule(painter, begin, last, socket)
        if self.inner:
            self._draw_mini(painter)

    def _draw_value(self, painter, row):
        is_hot = self.hot == Hit('value', row.name)
        if is_hot:
            painter.setPen(Qt.NoPen)
            painter.setBrush(look.color(look.LINE, .55))
            painter.drawRoundedRect(QRectF(8, row.y + 1, self.width - 16, ROW - 2), 5, 5)
        painter.setFont(look.sans(12))
        painter.setPen(look.color(look.FAINT))
        painter.drawText(QPointF(16, row.y + 16), row.name)
        left = 26 + look.width_of(row.name, look.sans(12))
        font = look.mono(12)
        painter.setFont(font)
        painter.setPen(look.color(look.FAINT if row.is_quiet and not is_hot else look.INK))
        painter.drawText(QRectF(left, row.y, self.width - left - 14, ROW), Qt.AlignVCenter | Qt.AlignRight,
                         look.shorten(show_value(row.text), font, self.width - left - 14))

    def _draw_rule(self, painter, begin, last, socket):
        """Wires that meet: a bracket, and the word for what happens there."""
        tag = self._rule_rect(begin, last)
        middle, x = tag.center().y(), tag.left() - 12
        painter.setPen(look.pen(look.GOLD, 1.3, .75))
        painter.setBrush(Qt.NoBrush)
        path = QPainterPath(QPointF(x, begin + 6))
        path.quadTo(QPointF(x + 5, begin + 6), QPointF(x + 5, begin + 13))
        path.lineTo(QPointF(x + 5, last + ROW - 13))
        path.quadTo(QPointF(x + 5, last + ROW - 6), QPointF(x, last + ROW - 6))
        painter.drawPath(path)
        painter.drawLine(QPointF(x + 5, middle), QPointF(tag.left(), middle))
        is_hot = self.hot == Hit('rule', socket.name)
        painter.setBrush(look.color(look.GOLD, .26 if is_hot else .13))
        painter.setPen(look.pen(look.GOLD, 1, .8 if is_hot else .45))
        painter.drawRoundedRect(tag, 7, 7)
        rule = socket.rule or 'queue'
        look.draw_glyph(painter, rule, QRectF(tag.left() + 7, middle - 6, 12, 12), look.GOLD, 1.8)
        painter.setFont(look.sans(13, 500))
        painter.setPen(look.color(look.GOLD))
        painter.drawText(tag.adjusted(24, 0, 0, 0), Qt.AlignVCenter, rule)
        if rule == 'prefer':
            painter.setFont(look.sans(11, 500))
            for place, row in enumerate([row for row in self.rows if row.name == socket.name], 1):
                painter.drawText(QPointF(x - 9, row.y + 16), str(place))

    def _draw_sockets(self, painter):
        for row in self.rows:
            if row.kind in ('input', 'more') and (row.kind == 'input' or self.hot or self.is_near):
                is_hot = self.hot and self.hot.kind == 'input' and self.hot.name == row.name and self.hot.end == row.end
                is_fed = row.end is not None
                tone = look.MINT if is_fed and str(row.end) in self.state.outs else look.WIRE if is_fed else look.GOLD
                tone = look.FAINT if row.kind == 'more' else tone
                look.draw_ring(painter, QPointF(0, row.y + ROW / 2), tone, filled=is_fed, size=6.5 if is_hot else 5)
        if self.outputs:
            for pin in (row.name for row in self.outs) if self.outs else ('',):
                is_hot = self.hot == Hit('output', pin)
                tone = look.MINT if pin in self.state.outs and self.state.count else look.WIRE
                look.draw_ring(painter, self.output_point(pin), tone, filled=True, size=6.5 if is_hot else 5)

    def _draw_name(self, painter):
        y = -9 - (4 if self.inner else 0)
        if self.part.is_named and self.outputs:
            painter.setFont(look.mono(13, 500))
            painter.setPen(look.color(look.SKY))
            painter.drawText(QPointF(6, y), f'{self.part.id} :=')
            y -= 17
        if self.part.note:
            painter.setFont(look.sans(12, italic=True))
            painter.setPen(look.color(look.FAINT))
            painter.drawText(QPointF(6, y), look.shorten(self.part.note, look.sans(12, italic=True), self.width + 60))

    def _draw_state(self, painter):
        state = self.state
        if self.problem or state.phase == 'failed':
            return self._draw_flag(painter, self.problem or state.text, look.RED)
        note = ENDED.get(state.phase, '')
        if state.phase == 'running':
            note = f'working… {state.took:.1f} s'
        elif state.act:
            note = state.act if state.is_real else f'would {state.act}'
        elif state.count:
            parts = [
                f'{state.took:.1f} s' if state.took >= 0.05 else '',
                f'{state.count} values' if state.count > 1 else '',
                state.facts.get('model', ''),
                'stand-in' if state.facts.get('stand_in') else '',
                'pretended' if state.facts.get('pretended') else '',
                f'picked {state.facts["picked"]}' if 'picked' in state.facts else '',
            ]
            note = ' · '.join(filter(None, parts))
        if self.is_pretending and not note:
            note = 'pretends to answer'
        text = state.text if state.count or state.act else ''
        if text and state.out and self.outs:
            text = f'{state.out}: {text}'
        self._draw_flag(painter, text, look.INK, note)

    def _draw_mini(self, painter):
        """The circuit inside, small, with its own parts lighting up while they work."""
        frame = QRectF(10, self.y_mini, self.width - 20, MINI)
        painter.setPen(look.pen(look.SKY if self.hot == Hit('inside') else look.LINE, 1, .8))
        painter.setBrush(look.color(look.INSET))
        painter.drawRoundedRect(frame, 7, 7)
        if self.mini is None:
            ids = [*self.inner.inputs, *(part.id for part in self.inner.parts), *([''] if self.inner.results else [])]
            wires = [(end.part, to) for end, to, _ in self.inner.wires()]
            sizes = {id: (30, 30) if id in self.inner.inputs or not id else (96, 44) for id in ids}
            self.mini = arrange(sizes, wires), sizes, wires
        places, sizes, wires = self.mini
        if not places:
            return
        left, top = (min(place[axis] for place in places.values()) for axis in (0, 1))
        wide = max(places[id][0] + sizes[id][0] for id in places) - left
        high = max(places[id][1] + sizes[id][1] for id in places) - top
        scale = min((frame.width() - 20) / wide, (frame.height() - 18) / max(high, 1), .5)
        painter.save()
        painter.setClipRect(frame)
        painter.translate(frame.center() - QPointF(wide, high) * scale / 2)
        painter.scale(scale, scale)
        for start, end in wires:
            if start in places and end in places:
                one = QPointF(places[start][0] - left + sizes[start][0], places[start][1] - top + sizes[start][1] / 2)
                other = QPointF(places[end][0] - left, places[end][1] - top + sizes[end][1] / 2)
                painter.setPen(look.pen(look.WIRE, 3.5, .8))
                painter.setBrush(Qt.NoBrush)
                painter.drawPath(look.bend(one, other))
        for id, (x, y) in places.items():
            state = self.inner_states.get(id)
            phase = state.phase if state else ''
            tone = look.MINT if phase in ('running', 'done') or id in self.inner.inputs or not id else look.LINE
            painter.setPen(look.pen(look.RED if phase == 'failed' else tone, 4, 1 if phase != 'done' else .7))
            painter.setBrush(
                look.color(look.MINT if phase == 'running' else look.CARD_TOP, 0.55 if phase == 'running' else 1)
            )
            box = QRectF(x - left, y - top, *sizes[id])
            (
                painter.drawEllipse(box.adjusted(5, 5, -5, -5))
                if sizes[id][0] == 30
                else painter.drawRoundedRect(box, 9, 9)
            )
        painter.restore()


def show_value(text):
    """A setting as it can be read at a glance. The full text is in the code and in the tip."""
    import ast
    try:
        value = ast.parse(text, mode='eval').body
    except SyntaxError:
        return text
    if isinstance(value, ast.Call) and getattr(value.func, 'id', '') in ('Model', 'Text'):
        words = [str(item.value) for item in value.args if isinstance(item, ast.Constant)]
        words += [str(item.value.value) for item in value.keywords if isinstance(item.value, ast.Constant)
                  and item.arg in ('name', 'path', 'effort')]
        return ' · '.join(words)
    if isinstance(value, ast.Constant) and isinstance(value.value, str):
        return f'“{value.value}”' if value.value else 'empty'
    return text


class WirePiece(QGraphicsItem):
    """A wire. `phase` is '', carried, or dropped, and `pulses` are values that are on their way now."""

    def __init__(self, start, end, to, socket):
        super().__init__()
        self.start, self.end, self.to, self.socket = start, end, to, socket
        self.phase, self.pulses = '', []
        self.is_picked = self.is_hot = False
        self.path = QPainterPath()
        self.setZValue(1)
        self.setAcceptHoverEvents(True)
        self.follow()

    @property
    def key(self):
        return self.end, self.to.id, self.socket

    def follow(self, others=()):
        """Find the way again. `others` are the frames of what it should go around."""
        self.prepareGeometryChange()
        start = self.start.pos() + self.start.output_point(self.end.pin)
        end = self.to.pos() + self.to.input_point(self.socket, self.end)
        self.path = look.bend(start, end)
        points = [self.path.pointAtPercent(step / 24) for step in range(25)]
        if lane := find_lane([(point.x(), point.y()) for point in points], others):
            self.path = look.bend_around(start, end, *lane)

    def boundingRect(self):
        return self.path.boundingRect().adjusted(-12, -12, 12, 12)

    def shape(self):
        stroker = QPainterPathStroker()
        stroker.setWidth(15)
        return stroker.createStroke(self.path)

    def hoverEnterEvent(self, event):
        self.is_hot = True
        self.update()

    def hoverLeaveEvent(self, event):
        self.is_hot = False
        self.update()

    def paint(self, painter, option, widget=None):
        painter.setRenderHint(QPainter.Antialiasing)
        painter.setBrush(Qt.NoBrush)
        # A dark edge, so that wires can be told apart where they cross. Not at the ends, where they share a ring.
        painter.setPen(look.pen(look.BACK, 7))
        painter.drawPath(self.path.trimmed(0.2, 0.8))
        name, width, alpha, style = look.WIRE, 2, .9, Qt.SolidLine
        if self.phase == 'carried':
            name, width = look.MINT, 2.4
        elif self.phase == 'dropped':
            name, alpha, style = look.FAINT, .6, Qt.DotLine
        if self.is_picked or self.is_hot:
            name, width, alpha = look.SKY, 3 if self.is_picked else 2.6, 1
        painter.setPen(look.pen(name, width, alpha, style))
        painter.drawPath(self.path)
        for progress in self.pulses:
            for step in range(9):
                behind = max(0, progress - step * .02)
                painter.setPen(Qt.NoPen)
                painter.setBrush(look.color('#d9fff1', .95 * (1 - step / 9) ** 1.5))
                painter.drawEllipse(self.path.pointAtPercent(min(1, behind)), 4.6 - step * .35, 4.6 - step * .35)
