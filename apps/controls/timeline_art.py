"""Painted marks shared by the Timeline, its Gallery and the details below it."""
from functools import lru_cache

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen
from PySide6.QtWidgets import QLabel, QWidget

from .theme import MINT, MUTED, font, pen

VIOLET = "#d1b7ff"
QUIET = "#9aa8bb"  # Secondary text beside a block. At least 6:1 on every Studio surface.
WIRE = "#7f95b4"
CHART = "#1b2330"
BAND = "#171e29"
RAISED = "#263243"
EDGE = "#303e52"

face = lru_cache(maxsize=64)(font)


def tint(color, alpha):
    tone = QColor(color)
    tone.setAlpha(alpha)
    return tone


def forms(text):
    """Text on the timeline can be a tuple that says the same thing, longest first."""
    return (text,) if isinstance(text, str) else text


def full(text):
    return forms(text)[0]


def elide(metrics, text, room):
    """Keep what tells names apart: the end of a file or model name, and the parts around a dot."""
    parts = text.split(" · ")
    longest = max(range(len(parts)), key=lambda i: metrics.horizontalAdvance(parts[i]))
    left = room - metrics.horizontalAdvance(text) + metrics.horizontalAdvance(parts[longest])
    if len(parts) > 1 and left > 44:
        parts[longest] = elide(metrics, parts[longest], left)
        return " · ".join(parts)
    return metrics.elidedText(text, Qt.ElideRight if " " in text else Qt.ElideMiddle, max(1, int(room)))


def fit(metrics, text, room):
    """The longest form that fits without cutting it, or None."""
    return next((form for form in forms(text) if metrics.horizontalAdvance(form) <= room), None)


def write(p, rect, text, color, size, weight=400, align=Qt.AlignLeft, spacing=0):
    p.setFont(face(size, weight, spacing))
    p.setPen(QColor(color))
    metrics = p.fontMetrics()
    shown = fit(metrics, text, rect.width())
    if shown is None:
        shown = elide(metrics, forms(text)[-1], rect.width())
    p.drawText(rect, align | Qt.AlignVCenter, shown)
    return metrics.horizontalAdvance(shown)


def box(p, rect, fill=None, stroke=None, radius=7, width=1.0, style=Qt.SolidLine):
    p.setBrush(QColor(fill) if fill is not None else Qt.NoBrush)
    p.setPen(QPen(QColor(stroke), width, style) if stroke is not None else Qt.NoPen)
    p.drawRoundedRect(rect, radius, radius)


def dot(p, x, y, color, radius=2.8):
    p.setPen(Qt.NoPen)
    p.setBrush(QColor(color))
    p.drawEllipse(QPointF(x, y), radius, radius)


def samples(p, rect, peaks, color=MINT):
    p.setPen(pen(color, 2.1))
    n = max(1, min(len(peaks), int(rect.width() // 4)))
    middle, peak = rect.center().y(), max(35, max(peaks))
    for i in range(n):
        start, end = i*len(peaks)//n, (i+1)*len(peaks)//n
        h = .65 + rect.height()*.47*max(peaks[start:end])/peak
        x = rect.left() + (i+.5)*rect.width()/n
        p.drawLine(QPointF(x, middle-h), QPointF(x, middle+h))


def _model(p, x, y):
    path = QPainterPath(QPointF(x+8, y))
    path.cubicTo(x+9, y+6, x+10, y+7, x+16, y+8)
    path.cubicTo(x+10, y+9, x+9, y+10, x+8, y+16)
    path.cubicTo(x+7, y+10, x+6, y+9, x, y+8)
    path.cubicTo(x+6, y+7, x+7, y+6, x+8, y)
    p.drawPath(path)


def _strokes(p, x, y, *lines):
    for a, b, c, d in lines:
        p.drawLine(QPointF(x+a, y+b), QPointF(x+c, y+d))


def icon(p, x, y, kind, color="#9dacc0"):
    """One 16 px mark per kind. The words beside it always say the same thing."""
    p.setPen(pen(color, 1.5))
    p.setBrush(Qt.NoBrush)
    if kind == "model":
        _model(p, x, y)
    elif kind == "luna":
        path = QPainterPath(QPointF(x+10, y+1))
        path.cubicTo(x+1, y+1, x-1, y+12, x+7, y+15)
        path.cubicTo(x+11, y+16.5, x+14.5, y+14, x+15.5, y+11)
        path.cubicTo(x+9, y+12.5, x+6, y+6.5, x+10, y+1)
        p.drawPath(path)
    elif kind in ("script", "program"):
        p.drawRoundedRect(QRectF(x, y+1, 16, 14), 3, 3)
        if kind == "script":
            _strokes(p, x, y, (4, 5.5, 6.5, 8), (6.5, 8, 4, 10.5), (8.5, 10.8, 12, 10.8))
        else:
            _strokes(p, x, y, (4, 5.5, 4, 10.5), (7, 5.5, 7, 10.5), (10, 5.5, 12, 5.5), (10, 10.5, 12, 10.5))
    elif kind == "tool":
        write(p, QRectF(x-2, y-1, 22, 18), "Aa", color, 13, 600)
    elif kind == "pipeline":
        for a in (3, 8, 13):
            _strokes(p, x, y, (5.5, a, 15, a))
        for a in (3, 8, 13):
            dot(p, x+1.8, y+a, color, 1.6)
    elif kind == "prompt":
        p.drawRoundedRect(QRectF(x+2, y, 12, 16), 2.5, 2.5)
        p.setPen(pen(color, 1.2))
        _strokes(p, x, y, (5, 5, 11, 5), (5, 8, 11, 8), (5, 11, 9, 11))
    elif kind == "file":
        p.drawRoundedRect(QRectF(x+2, y, 12, 16), 2.5, 2.5)
    elif kind == "speech":
        p.drawRoundedRect(QRectF(x+5, y, 6, 9), 3, 3)
        p.drawArc(QRectF(x+2.5, y+2, 11, 10), 180*16, 180*16)
        _strokes(p, x, y, (8, 12, 8, 15.5))
    elif kind == "words":
        p.drawRoundedRect(QRectF(x, y+2, 16, 12), 3, 3)
        _strokes(p, x, y, (4, 6.5, 12, 6.5), (4, 9.8, 9, 9.8))
    elif kind == "deliver":
        _strokes(p, x, y, (1, 8, 12.5, 8), (8.5, 4, 12.5, 8), (12.5, 8, 8.5, 12), (15.7, 2, 15.7, 14))
    elif kind == "command":
        path = QPainterPath(QPointF(x+9, y))
        for a, b in ((3, 9), (8, 9), (7, 16), (13, 6.5), (8, 6.5), (9, 0)):
            path.lineTo(x+a, y+b)
        p.drawPath(path)
    elif kind == "missing":
        p.drawEllipse(QRectF(x+.5, y+.5, 15, 15))
        _strokes(p, x, y, (8, 4, 8, 9), (8, 11.7, 8, 11.8))
    elif kind == "add":
        _strokes(p, x, y, (8, 2.5, 8, 13.5), (2.5, 8, 13.5, 8))


class Mark(QWidget):
    """The same icon as a widget, beside a heading."""
    def __init__(self, kind="script", color="#9dacc0"):
        super().__init__()
        self.kind, self.color = kind, color
        self.setFixedSize(22, 22)

    def set(self, kind, color="#9dacc0"):
        self.kind, self.color = kind, color
        self.update()

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        icon(p, 3, 3, self.kind, self.color)
        p.end()


class Chip(QLabel):
    """A state in words. Its color only repeats them."""
    def __init__(self, text="", color=MUTED):
        super().__init__()
        self.setTextFormat(Qt.PlainText)
        self.setFont(font(12, 500))
        self.say(text, color)

    def say(self, text, color=MUTED, tip=""):
        tone = QColor(color)
        rgb = f"{tone.red()},{tone.green()},{tone.blue()}"
        self.setText(text)
        self.setToolTip(tip)
        self.setAccessibleName(tip or text)
        self.setStyleSheet(f"QLabel {{color:{color}; background:rgba({rgb},26); border:1px solid rgba({rgb},105);"
                           " border-radius:11px; padding:2px 9px;}")
        self.setVisible(bool(text))
