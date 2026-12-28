"""Draw one pipeline on the clock of a recording. Block widths are not measured times.

The settings stay above the numbered steps and the ending stays below them. Only the steps scroll,
and on a low window not even they do, because the page around the chart scrolls instead.
One wire leaves Stop, or Luna when its edits are used. Every step joins it and it ends in Deliver.
"""
from dataclasses import dataclass

from PySide6.QtCore import QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QFontMetrics, QPainter, QPainterPath
from PySide6.QtWidgets import QAbstractButton, QFrame, QScrollArea, QSizePolicy, QWidget

from .theme import Button, GOLD, INK, LINE, MINT, MUTED, RED, SKY, box as layout, pen
from .timeline_art import (
    BAND, CHART, EDGE, QUIET, RAISED, VIOLET, WIRE, box, dot, face, fit, full, icon, samples, tint, write,
)

SETTING, STEP, END = "setting", "step", "end"
HEIGHTS = {SETTING: 46, STEP: 54, END: 54}
DENSE = {SETTING: 38, STEP: 46, END: 46}
STOP = "#a08d55"
LABEL = 55  # Where the words of a row start


@dataclass(frozen=True)
class Track:
    """One row. Its texts can be tuples of the same words, longest first, for narrow windows."""
    key: int | str
    title: str | tuple
    subtitle: str | tuple
    block: str | tuple = ""
    when: str = "after"  # during, segments, after, phrase or off
    color: str = VIOLET
    role: str = STEP
    icon: str = "script"
    number: int = 0
    note: str | tuple = ""  # Beside a setting, right of Stop
    link: str = ""       # What Enter or a click at the right edge does
    wire: str = ""       # start, pass, join or end
    time: str = ""
    share: float = 0
    problem: str = ""
    tip: str = ""
    strong: bool = False

    @property
    def spoken(self):
        place = f"Step {self.number}, " if self.number else ""
        texts = (self.title, self.subtitle, self.problem or self.block, self.note)
        return place + ". ".join([full(s) for s in texts if s] + ([f"Last run {self.time}"] if self.time else []))


def columns(width):
    left = max(212, min(272, int(width*.32)))
    return left, left + int((width-left)*.35)


def ground(p, w, h, chart, tone, line=True):
    """The clock behind every row, and behind any space left under the last step."""
    left, stop = chart.columns
    p.fillRect(0, 0, w, h, QColor(tone))
    if line:
        p.fillRect(0, 0, w, 1, QColor(LINE))
    for i in range(1, 4):
        p.fillRect(left+(stop-left)*i//4, int(line), 1, h, QColor("#263142"))
    p.fillRect(left, int(line), 1, h, QColor(LINE))
    p.fillRect(stop, 0, 1, h, QColor(STOP))


def seconds(ms):
    return "" if ms is None else f"{ms/1000:.1f} s" if ms < 99950 else f"{ms/1000:.0f} s"


class Ruler(QWidget):
    def __init__(self, chart):
        super().__init__()
        self.chart = chart
        self.setFixedHeight(29)

    def paintEvent(self, event):
        p = QPainter(self)
        w = self.width()
        left, stop = self.chart.columns
        write(p, QRectF(14, 1, left-20, 27), "SETTINGS", MUTED, 11, 600, spacing=1.2)
        named = stop-left > 172  # A narrow chart keeps the line. The words right of it name it.
        write(p, QRectF(left+11, 1, stop-left-(62 if named else 18), 27), ("WHILE YOU SPEAK", "SPEAKING"), MUTED, 11, 600,
              spacing=1.2)
        if named:
            write(p, QRectF(stop-54, 1, 46, 27), "STOP", GOLD, 11, 600, Qt.AlignRight, spacing=1.2)
        right = write(p, QRectF(stop+14, 1, w-stop-20, 27), "AFTER YOU STOP", MUTED, 11, 600, spacing=1.2)
        if (room := w-stop-34-right) > 70:
            write(p, QRectF(stop+20+right, 1, room, 27), self.chart.total, QUIET, 12, align=Qt.AlignRight)
        p.fillRect(stop, 7, 1, self.height()-7, QColor(STOP))
        p.end()


class Lane(QAbstractButton):
    """A real control per row, so a keyboard or screen reader can use the timeline."""
    def __init__(self, chart, track):
        super().__init__()
        self.chart = chart
        self.setCheckable(True)
        self.setAttribute(Qt.WA_Hover)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.link = QRectF()
        self.set(track)

    def set(self, track):
        self.track = track
        self.setFixedHeight(self.chart.heights[track.role])
        self.setAccessibleName(track.spoken)
        self.setToolTip(track.tip)
        self.update()

    def nextCheckState(self):
        pass  # The chart decides which row is selected.

    def sizeHint(self):
        return QSize(300, self.chart.heights[self.track.role])

    def mousePressEvent(self, event):
        if event.button() == Qt.LeftButton:
            self.chart.select(self.track.key, focus=True)
            if self.link.contains(event.position()):
                self.chart.activated.emit()
        event.accept()

    def mouseReleaseEvent(self, event):
        event.accept()

    def mouseDoubleClickEvent(self, event):
        if event.button() == Qt.LeftButton and not self.link.contains(event.position()):
            self.chart.activated.emit()
        event.accept()

    def keyPressEvent(self, event):
        key, plain = event.key(), not event.modifiers() & ~Qt.KeypadModifier
        if plain and key in (Qt.Key_Up, Qt.Key_Down):
            self.chart.step(-1 if key == Qt.Key_Up else 1)
        elif plain and key in (Qt.Key_Home, Qt.Key_End):
            self.chart.step(-len(self.chart.tracks) if key == Qt.Key_Home else len(self.chart.tracks))
        elif plain and key in (Qt.Key_Return, Qt.Key_Enter):
            self.chart.activated.emit()
        elif plain and key == Qt.Key_A:
            self.chart.adding.emit()
        elif plain and key == Qt.Key_Delete:
            self.chart.removing.emit()
        else:
            event.ignore()  # Not Space. It would look like a way to apply something.

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        t, chart = self.track, self.chart
        w, h = self.width(), self.height()
        left, stop = chart.columns
        middle = h/2
        selected = self.isChecked()
        ground(p, w, h, chart, RAISED if selected else "#202a38" if self.underMouse() else
               BAND if t.role == SETTING else CHART)
        if selected:
            # Below the wire, which has to stay whole from Stop to Deliver.
            box(p, QRectF(1.2, 1.2, w-2.4, h-2.4), None, SKY if self.hasFocus() else "#61728c", 6, 1.7)
        if t.number:
            write(p, QRectF(11, 0, 20, h), str(t.number), INK if selected else MUTED, 13, 600)
        icon(p, 31, middle-8, "missing" if t.problem else t.icon,
             RED if t.problem else t.color if t.strong or selected else "#9dacc0")
        room, tight = left-LABEL-6, h < 44
        write(p, QRectF(LABEL, middle-(18.5 if tight else 20.5), room, 21), t.title, INK, 15, 500)
        write(p, QRectF(LABEL, middle-(1 if tight else 0), room, 19), t.subtitle, RED if t.problem else MUTED, 13)
        self.link = QRectF()
        edge = min(w, chart.edge)  # Every block ends at the same place, with or without a scroll bar.
        if t.role == SETTING:
            self.setting(p, t, edge, h, left, stop)
        else:
            self.result(p, t, edge, h, left, stop)
        p.end()

    def wire(self, p, t, trunk, x, h, origin):
        """Every row paints its own part, so the line stays whole while the steps scroll."""
        middle = h/2
        p.setPen(pen(WIRE, 1.7))
        p.setBrush(Qt.NoBrush)
        if t.wire == "start":
            path = QPainterPath(origin)
            if abs(origin.x()-trunk) > 1:
                path.cubicTo(QPointF(trunk, middle), QPointF(trunk, middle+3), QPointF(trunk, h))
            else:
                path.lineTo(trunk, h)
            p.drawPath(path)
            dot(p, origin.x(), origin.y(), WIRE, 3.2)
        elif t.wire == "end":
            path = QPainterPath(QPointF(trunk, 0))
            path.lineTo(trunk, middle-15)
            path.cubicTo(trunk, middle-5, trunk+5, middle, x, middle)
            p.drawPath(path)
        elif t.wire:
            p.drawLine(QPointF(trunk, 0), QPointF(trunk, h))
            if t.wire == "join":
                p.drawLine(QPointF(trunk, middle), QPointF(x, middle))
                dot(p, trunk, middle, WIRE)

    def setting(self, p, t, w, h, left, stop):
        chart, middle = self.chart, h/2
        inset = 26 if chart.phrases and t.key != "speech" else 10  # The wire passes left of these blocks.
        speaking = QRectF(left+inset, 6, stop-left-inset-10, h-12)
        trunk = chart.trunk
        origin = (QPointF(trunk, speaking.bottom()) if chart.phrases else
                  QPointF(speaking.right(), middle) if t.key == "luna" else QPointF(stop+.5, middle))
        late = t.when == "after" and t.key == "luna"
        block = QRectF(stop+30, 6, w-stop-42, h-12) if late else speaking
        self.wire(p, t, trunk, stop+30, h, origin)
        tone = t.color
        if t.when == "off":
            box(p, block, None, "#4a5a71", 7, 1.2, Qt.DashLine)
        elif t.when == "segments":
            count = max(2, min(4, int(block.width())//62))
            for i in range(count):
                part = QRectF(block.left()+block.width()*i/count, block.top(), block.width()/count-3, block.height())
                shade = SKY if i % 2 else MINT
                box(p, part, tint(shade, 24), tint(shade, 95), 6)
                if not chart.peaks:
                    write(p, part, f"Part {i+1}", shade, 13, 500, Qt.AlignCenter)
        else:
            box(p, block, tint(tone, 44 if t.strong else 22), tone if t.strong else tint(tone, 100), 7,
                1.3 if t.strong else 1)
        if t.key == "speech" and chart.peaks:
            samples(p, block.adjusted(8, 4, -10, -4), chart.peaks)
        elif t.block and t.when != "segments":
            write(p, block.adjusted(9, 0, -9, 0), t.block, MUTED if t.when == "off" else tone, 13, 500, Qt.AlignCenter)
        right = w-14
        if t.link:
            width = write(p, QRectF(stop+30, 0, right-stop-30, h), t.link + "  ›", SKY, 13, 500, Qt.AlignRight)
            self.link = QRectF(right-width-10, 0, width+24, h)
        if t.note and not late:
            # Only an aside. The details say the same, so it is left out before it is cut. Every row
            # leaves room for the widest link, so rows that say the same thing use the same words.
            links = QFontMetrics(face(13, 500))
            room = right-stop-44 - max(links.horizontalAdvance(x.link + "  ›") for x in chart.tracks if x.role == SETTING)
            if fit(QFontMetrics(face(13)), t.note, room):
                write(p, QRectF(stop+30, 0, room, h), t.note, INK if t.strong else QUIET, 13)

    def result(self, p, t, w, h, left, stop):
        chart = self.chart
        trunk = chart.trunk
        x = trunk+16
        self.wire(p, t, trunk, x, h, QPointF(trunk, 0))
        block = QRectF(x, 7, w-12-x, h-14)
        tone = RED if t.problem else t.color
        if chart.phrases:  # These blocks lie across the Stop line, which may not cross their words.
            box(p, block, RAISED if self.isChecked() else CHART)
        if t.when == "off":
            box(p, block, None, "#5b6d87", 7, 1.2, Qt.DashLine)
        else:
            box(p, block, tint(tone, 38 if t.strong else 24), tone if t.strong else tint(tone, 105), 7,
                1.3 if t.strong else 1)
        room, weight, text = block.width()-22, 500 if t.strong or t.when == "off" else 400, t.problem or t.block
        if t.time and (room > 210 or fit(QFontMetrics(face(14, weight)), text, room-58)):
            write(p, QRectF(block.right()-66, block.top(), 55, block.height()), t.time, MUTED, 13, 500, Qt.AlignRight)
            room -= 58
        write(p, QRectF(x+11, block.top(), room, block.height()), text,
              RED if t.problem else tone if t.strong else SKY if t.when == "off" else INK, 14, weight)
        if t.share:
            box(p, QRectF(x+8, block.bottom()-4, max(3, (block.width()-16)*min(1, t.share)), 2), tone, None, 1)


class Steps(QWidget):
    """Holds the numbered steps. Space under the last one still carries the clock and the wire."""
    def __init__(self, chart):
        super().__init__()
        self.chart = chart

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        ground(p, self.width(), self.height(), self.chart, CHART, line=False)
        p.setPen(pen(WIRE, 1.7))
        p.drawLine(QPointF(self.chart.trunk, 0), QPointF(self.chart.trunk, self.height()))
        p.end()


class Divider(QWidget):
    """Names the steps and carries the wire past the settings."""
    def __init__(self, chart):
        super().__init__()
        self.chart = chart
        self.setFixedHeight(34)
        row = layout(self, margin=(0, 0, 9, 0))
        row.addStretch()
        self.add = Button("+  Add step", chart.adding.emit, "link", name="Add a step after the selected one")
        self.add.setFixedHeight(28)
        self.add.setToolTip("A")
        row.addWidget(self.add)

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        w, h = self.width(), self.height()
        left, stop = self.chart.columns
        p.fillRect(self.rect(), QColor(CHART))
        p.fillRect(0, 0, w, 2, QColor("#3b4a60"))
        p.fillRect(stop, 0, 1, h, QColor(STOP))
        used = write(p, QRectF(14, 1, left-20, h), "STEPS", INK, 11, 600, spacing=1.2)
        trunk = self.chart.trunk
        room = trunk-34-used
        write(p, QRectF(26+used, 1, room, h), self.chart.order, QUIET, 12)
        p.setPen(pen(WIRE, 1.7))
        p.drawLine(QPointF(trunk, 0), QPointF(trunk, h))
        p.end()


class Tracks(QFrame):
    currentRowChanged = Signal(int)
    activated = Signal()
    adding = Signal()
    removing = Signal()

    def __init__(self):
        super().__init__()
        self.setObjectName("chart")
        self.setStyleSheet(f"QFrame#chart {{background:{CHART}; border:1px solid {EDGE}; border-radius:12px;}}")
        self.setAccessibleName("Processing timeline")
        self.peaks, self.phrases, self.total, self.order = [], False, "", ""
        self.heights, self.whole = HEIGHTS, False
        self.tracks, self.key = [], None
        self.lanes = {SETTING: [], STEP: [], END: []}
        body = layout(self, vertical=True, gap=0, margin=(1, 1, 1, 8))
        self.ruler = Ruler(self)
        self.divider = Divider(self)
        self.settings, self.steps, self.ending = QWidget(), Steps(self), QWidget()
        self.hold = {role: layout(host, vertical=True, gap=0) for role, host in
                     ((SETTING, self.settings), (STEP, self.steps), (END, self.ending))}
        self.hold[STEP].setAlignment(Qt.AlignTop)
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        self.scroll.setFocusPolicy(Qt.NoFocus)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.scroll.setWidget(self.steps)
        self.scroll.setMinimumHeight(1)  # Qt's own minimum is taller than one step and would push the rows apart.
        self.scroll.verticalScrollBar().rangeChanged.connect(lambda *_: self.repaint_rows())
        for widget in (self.ruler, self.settings, self.divider):
            body.addWidget(widget)
        body.addWidget(self.scroll, 1)
        body.addWidget(self.ending)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Maximum)

    @property
    def columns(self):
        """Every row uses the same clock, with or without a scroll bar beside it."""
        return columns(self.width())

    @property
    def trunk(self):
        """Where the wire runs down. It starts at Stop, or at each phrase."""
        return self.columns[0 if self.phrases else 1] + 14

    @property
    def edge(self):
        return self.scroll.viewport().width()

    def repaint_rows(self):
        for lane in self.every():
            lane.update()

    def height_for(self, steps, heights=None):
        heights = heights or self.heights
        outer, inner = self.contentsMargins(), self.layout().contentsMargins()
        fixed = sum(m.top() + m.bottom() for m in (outer, inner)) + self.ruler.height() + self.divider.height()
        return fixed + heights[SETTING]*len(self.lanes[SETTING]) + heights[END]*len(self.lanes[END]) + round(heights[STEP]*steps)

    @property
    def shortest(self):
        """Half a row more than fits says that the list continues."""
        count = len(self.lanes[STEP])
        return count if self.whole or count < 3 else 2.5

    def sizeHint(self):
        return QSize(640, self.height_for(len(self.lanes[STEP])))

    def minimumSizeHint(self):
        return QSize(440, self.height_for(self.shortest))

    def settle(self, room):
        """Tighten the rows before scrolling them. True if even that is too tall, so the page has to scroll."""
        count = len(self.lanes[STEP])
        heights = HEIGHTS if self.height_for(count, HEIGHTS) <= room-70 else DENSE  # The details use the rest.
        low = heights is DENSE and self.height_for(min(count, 2.5), DENSE) > room
        if (low, heights) != (self.whole, self.heights):
            self.whole, self.heights = low, heights
            self.scroll.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff if low else Qt.ScrollBarAsNeeded)
            for lane in self.every():
                lane.set(lane.track)
            self.updateGeometry()
        return low

    def show_tracks(self, tracks, selected, *, peaks=(), phrases=False, total="", order=""):
        """Reuse the rows, so focus and the scroll position survive every edit."""
        self.peaks, self.phrases, self.total, self.order = list(peaks), phrases, total, order
        self.tracks = list(tracks)
        focused = any(lane.hasFocus() for lane in self.every())
        for role, lanes in self.lanes.items():
            wanted = [t for t in self.tracks if t.role == role]
            while len(lanes) > len(wanted):
                lane = lanes.pop()
                self.hold[role].removeWidget(lane)
                lane.hide()
                lane.deleteLater()
            for lane, track in zip(lanes, wanted):
                lane.set(track)
            for track in wanted[len(lanes):]:
                lane = Lane(self, track)
                lanes.append(lane)
                self.hold[role].addWidget(lane)
        keys = [t.key for t in self.tracks]
        self.key = selected if selected in keys else next((t.key for t in self.tracks if t.role != SETTING), keys[0])
        self.mark(focused)
        self.updateGeometry()
        self.ruler.update()
        self.divider.update()

    def every(self):
        return [lane for role in (SETTING, STEP, END) for lane in self.lanes[role]]

    def mark(self, focus):
        for lane in self.every():
            current = lane.track.key == self.key
            lane.setChecked(current)
            # Tab reaches the timeline once. The arrow keys move inside it.
            lane.setFocusPolicy(Qt.StrongFocus if current else Qt.ClickFocus)
            if current:
                self.setFocusProxy(lane)
                if focus:
                    lane.setFocus()
                if lane.track.role == STEP:
                    self.scroll.ensureWidgetVisible(lane, 0, 0)
            lane.update()

    def track(self, key=None):
        return next((t for t in self.tracks if t.key == (self.key if key is None else key)), None)

    def row(self):
        return next((i for i, t in enumerate(self.tracks) if t.key == self.key), -1)

    def select(self, key, *, focus=False):
        if self.track(key) is None:
            return
        changed = key != self.key
        self.key = key
        self.mark(focus)
        if changed:
            self.currentRowChanged.emit(self.row())

    def step(self, amount):
        if self.tracks:
            row = max(0, min(len(self.tracks)-1, self.row()+amount))
            self.select(self.tracks[row].key, focus=True)

    def show_levels(self, peaks):
        self.peaks = list(peaks)
        for lane in self.lanes[SETTING]:
            lane.update()
