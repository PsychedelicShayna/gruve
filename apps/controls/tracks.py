"""Draw the recording on a common clock. Block widths illustrate phases, not measured latency."""
from dataclasses import dataclass
from html import escape

from PySide6.QtCore import QPointF, QRectF, QSize, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath
from PySide6.QtWidgets import QAbstractItemView, QListWidget, QListWidgetItem, QStyledItemDelegate, QStyle, QWidget

from .theme import GOLD, INK, LINE, MINT, MUTED, SKY, font, pen

VIOLET = "#d1b7ff"


@dataclass(frozen=True)
class Track:
    key: int | str
    title: str
    subtitle: str
    block: str
    when: str = "after"
    color: str = VIOLET
    tip: str = ""


def columns(width):
    left = min(220, int(width*.27))
    stop = left + int((width-left)*.64)
    return left, stop


def write(p, rect, text, color, size, weight=400, align=Qt.AlignLeft):
    p.setFont(font(size, weight))
    p.setPen(QColor(color))
    text = p.fontMetrics().elidedText(text, Qt.ElideRight, max(1, int(rect.width())))
    p.drawText(rect, align | Qt.AlignVCenter, text)


def samples(p, rect, peaks):
    p.setPen(pen(MINT, 2.1))
    n = max(1, min(len(peaks), int(rect.width() // 4)))
    middle, peak = rect.center().y(), max(35, max(peaks))
    for i in range(n):
        start, end = i*len(peaks)//n, (i+1)*len(peaks)//n
        h = .65 + rect.height()*.47*max(peaks[start:end])/peak
        x = rect.left() + (i+.5)*rect.width()/n
        p.drawLine(QPointF(x, middle-h), QPointF(x, middle+h))


def block(p, x, width, text, color, *, dim=False):
    rect = QRectF(x, 13, max(3, width), 32)
    tone = QColor(color)
    tone.setAlpha(14 if dim else 28)
    p.setBrush(tone)
    tone.setAlpha(62 if dim else 115)
    p.setPen(tone)
    p.drawRoundedRect(rect, 6, 6)
    if width >= 36:
        write(p, rect.adjusted(8, 0, -8, 0), text, color, 13, 500, Qt.AlignCenter)


class Ruler(QWidget):
    def __init__(self, tracks):
        super().__init__()
        self.tracks = tracks
        self.setFixedHeight(31)

    def paintEvent(self, event):
        p = QPainter(self)
        left, stop = columns(self.tracks.viewport().width())
        write(p, QRectF(14, 0, left-23, 30), "STAGES", MUTED, 11, 600)
        write(p, QRectF(left+10, 0, stop-left-68, 30), "WHILE SPEAKING", MUTED, 11, 600)
        write(p, QRectF(stop-58, 0, 49, 30), "STOP", GOLD, 11, 600, Qt.AlignRight)
        write(p, QRectF(stop+12, 0, self.width()-stop-20, 30), "AFTER STOP", MUTED, 11, 600)
        p.end()


class PaintTrack(QStyledItemDelegate):
    def sizeHint(self, option, index):
        return QSize(0, 58)

    def paint(self, p, option, index):
        lane = index.data(Qt.UserRole)
        chart = self.parent()
        p.save()
        p.translate(option.rect.topLeft())
        w = option.rect.width()
        left, stop = columns(w)
        selected = option.state & QStyle.State_Selected
        hover = option.state & QStyle.State_MouseOver
        bg = "#213338" if selected else "#242e40" if hover else "#1b2330"
        p.fillRect(0, 0, w, 58, QColor(bg))
        if selected:
            p.fillRect(0, 0, 3, 58, QColor(MINT))
        p.fillRect(0, 0, w, 1, QColor(LINE))
        p.fillRect(left, 0, 1, 58, QColor(LINE))
        p.fillRect(stop, 0, 1, 58, QColor("#887850"))
        for i in range(1, 4):
            p.fillRect(left+(stop-left)*i//4, 0, 1, 58, QColor("#293546"))
        p.setRenderHint(QPainter.Antialiasing)
        color = MINT if selected else INK
        write(p, QRectF(12, 1, 24, 56), f"{index.row()+1:02}", MUTED, 12, 500)
        write(p, QRectF(41, 7, left-50, 22), lane.title, color, 15, 500)
        write(p, QRectF(41, 28, left-50, 22), lane.subtitle, MUTED, 13)
        inner = left+10
        length = stop-inner-10
        if lane.when == "audio" and chart.peaks:
            samples(p, QRectF(inner, 9, length, 40), chart.peaks)
        elif lane.when == "segments":
            # Example pieces only. The actual recording stores levels rather than cut times.
            count = max(2, min(4, length//98))
            for i in range(count):
                block(p, inner+length*i/count, length/count-5, f"Part {i+1}",
                      SKY if i%2 else MINT)
        elif lane.when == "editing":
            block(p, inner, length, lane.block, lane.color)
            block(p, stop+10, w-stop-21, "Check final words", lane.color, dim=True)
        elif lane.when == "phrase":
            block(p, inner, length, lane.block + "  ·  Each phrase", lane.color)
            block(p, stop+10, w-stop-21, "Last phrase if any", lane.color, dim=True)
        elif lane.when in ("audio", "during", "off", "revising"):
            block(p, inner, length, lane.block, lane.color, dim=lane.when == "off")
        else:
            path = QPainterPath()
            path.moveTo(stop-28, 0)
            path.cubicTo(stop-28, 25, stop-12, 29, stop+10, 29)
            p.setPen(pen("#677b97", 1.4))
            p.setBrush(Qt.NoBrush)
            p.drawPath(path)
            block(p, stop+10, w-stop-21, lane.block, lane.color)
        p.restore()


class Tracks(QListWidget):
    def __init__(self):
        super().__init__()
        self.setAccessibleName("Processing timeline")
        self.peaks = []
        self.setStyleSheet("QListWidget {background:#1b2330; border:0; padding:0;} "
                           "QListWidget:focus {border:0;} QListWidget::item {padding:0;}")
        self.setItemDelegate(PaintTrack(self))
        self.setMouseTracking(True)
        self.setUniformItemSizes(True)
        self.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.ruler = Ruler(self)
        self.verticalScrollBar().rangeChanged.connect(lambda *_: self.ruler.update())

    def show_tracks(self, lanes, selected, peaks):
        self.peaks = peaks
        self.blockSignals(True)
        self.clear()
        pick = 0
        for i, lane in enumerate(lanes):
            if lane.key == selected:
                pick = i
            item = QListWidgetItem(f"{lane.title} · {lane.subtitle} · {lane.block}")
            item.setData(Qt.UserRole, lane)
            item.setToolTip(escape((lane.tip or item.text())[:400]))
            self.addItem(item)
        self.setFixedHeight(58*min(7, len(lanes)))
        self.setCurrentRow(pick)
        self.blockSignals(False)
        self.ruler.update()

    @property
    def key(self):
        if self.currentItem():
            return self.currentItem().data(Qt.UserRole).key
