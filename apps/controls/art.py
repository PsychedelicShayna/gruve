"""GRUVE's state indicator, sampled waveform and menu icons."""

import math
import time

from PySide6.QtCore import QPointF, QRectF, QTimer, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath, QRadialGradient
from PySide6.QtWidgets import QWidget

from .theme import MINT, pen


class Orb(QWidget):
    """One orbit on opening, then move only while the service is busy."""

    def __init__(self):
        super().__init__()
        self.setFixedSize(54, 54)
        self.phase = ""
        self.reduced = False
        self.start = time.monotonic()
        self.tick = QTimer(self)
        self.tick.setInterval(40)
        self.tick.timeout.connect(self.update)
        self.tick.start()

    def show_state(self, phase):
        if phase != self.phase:
            self.phase = phase
            self.update()
            if not self.reduced and self.busy:
                self.tick.start()

    @property
    def busy(self):
        return self.phase in ("starting", "connected", "recording", "transcribing", "delivering")

    def paintEvent(self, event):
        elapsed = time.monotonic() - self.start
        opening = min(1.0, elapsed / 1.25)
        if self.reduced or (not self.busy and opening == 1.0):
            self.tick.stop()
            elapsed, opening = 0, 1.0
        angle = math.tau * (1 - opening) ** 3
        if self.busy and opening == 1.0:
            angle -= (elapsed - 1.25) * 1.9
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        p.translate(27, 27)
        p.rotate(-24)
        orbit = QRectF(-26, -9, 52, 18)
        p.setPen(pen("#62858f", 1.15))
        p.drawEllipse(orbit)
        p.rotate(24)
        gradient = QRadialGradient(-8, -13, 42)
        for fraction, color in (
            (0, "#eefef8"),
            (0.18, "#a1f6de"),
            (0.49, "#65d9c8"),
            (0.77, "#7a9afa"),
            (1, "#6b5396"),
        ):
            gradient.setColorAt(fraction, QColor(color))
        p.setPen(Qt.NoPen)
        p.setBrush(gradient)
        p.drawEllipse(QPointF(0, 0), 21, 21)
        p.setPen(pen("#142532", 2.05))
        for i, height in enumerate((1, 3, 5, 11, 6, 15, 9, 5, 8, 3, 1)):
            x = (i - 5) * 3.35
            h = height * 0.79
            if self.phase in ("recording", "connected") or opening < 1:
                h *= 0.84 + 0.33 * math.sin(10 * elapsed + i * 1.25)
            p.drawLine(QPointF(x, -h), QPointF(x, h))
        p.rotate(-24)
        p.setBrush(Qt.NoBrush)
        p.setPen(pen("#caf8f6", 1.25))
        p.drawArc(orbit, 179 * 16, 182 * 16)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor("#fff"))
        p.drawEllipse(QPointF(math.cos(angle) * 25.5, math.sin(angle) * 9), 2, 2)
        p.end()


class Wave(QWidget):
    def __init__(self, height=30):
        super().__init__()
        self.setFixedHeight(height)
        self.peaks = []
        self.setAccessibleName("Recorded levels")

    def show_peaks(self, peaks):
        self.peaks = peaks
        self.setVisible(bool(peaks))
        self.update()

    def paintEvent(self, event):
        if not self.peaks:
            return
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        n = max(1, min(len(self.peaks), self.width() // 4))
        m = self.height() / 2
        peak = max(30, max(self.peaks))
        p.setPen(pen(MINT, 2.15))
        for index in range(n):
            start, end = (i * len(self.peaks) // n for i in (index, index + 1))
            h = 0.5 + (m - 2) * max(self.peaks[start:end]) / peak
            x = (index + 0.5) * self.width() / n
            p.drawLine(QPointF(x, m - h), QPointF(x, m + h))
        p.end()


class Glyph(QWidget):
    def __init__(self, kind):
        super().__init__()
        self.kind = kind
        self.setFixedSize(23, 24)

    def paintEvent(self, e):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        p.setPen(pen("#9dacc0", 1.55))
        p.setBrush(Qt.NoBrush)
        k = self.kind
        if k == 0:
            p.drawRoundedRect(QRectF(8, 3, 7, 12), 3.5, 3.5)
            p.drawArc(QRectF(5, 5, 13, 13), 180 * 16, 180 * 16)
            p.drawLine(11, 18, 11, 21)
            p.drawLine(8, 21, 15, 21)
        if k == 1:
            p.drawArc(QRectF(3, 4, 16, 16), 110 * 16, 236 * 16)
            path = QPainterPath(QPointF(8.8, 4.7))
            path.cubicTo(5.9, 11.4, 11, 17, 18.9, 14.1)
            p.drawPath(path)
            for a, b, c in [(16, 6, 2.5), (20, 10, 1)]:
                p.drawLine(QPointF(a - c, b), QPointF(a + c, b))
                p.drawLine(QPointF(a, b - c), QPointF(a, b + c))
        if k == 2:
            p.drawRoundedRect(QRectF(2.5, 4, 18, 15), 3, 3)
            p.drawLine(6, 9, 17, 9)
            p.drawLine(6, 14, 13, 14)
        if k == 3:
            for i, j in enumerate([2, 6, 9, 5, 3]):
                p.drawLine(3 + 4 * i, 12 - j, 3 + 4 * i, 12 + j)
        if k == 4:
            p.drawRoundedRect(QRectF(3, 5, 17, 16), 2, 2)
            p.setBrush(QColor("#171c25"))
            p.drawRoundedRect(QRectF(8, 3, 7, 4), 1.2, 1.2)
            p.drawLine(8, 12, 15, 12)
            p.drawLine(8, 16, 13, 16)
        if k == 5:
            p.drawEllipse(QPointF(11.5, 12), 8, 8)
            p.drawLine(11, 8, 11, 16)
            p.drawLine(8, 16, 14, 16)
            p.drawLine(8, 10, 11, 8)
        if k == 6:
            p.drawRoundedRect(QRectF(5, 2, 13, 20), 3, 3)
            p.drawLine(10, 19, 13, 19)
        if k == 7:
            p.drawEllipse(QPointF(11.5, 12), 8.7, 8.7)
            p.drawLine(11, 7, 11, 12)
            p.drawLine(11, 12, 15, 14)
        if k == 8:
            for y in (6, 12, 18):
                p.drawPoint(4, y)
                p.drawLine(9, y, 20, y)
        if k == 9:
            p.drawArc(QRectF(3, 4, 17, 17), 155 * 16, -300 * 16)
            p.drawPolyline([QPointF(2, 4), QPointF(3, 10), QPointF(9, 9)])
            p.drawLine(11, 8, 11, 13)
            p.drawLine(11, 13, 15, 15)
        if k == 10:
            for y, x in ((5, 14), (12, 8), (19, 16)):
                p.drawLine(3, y, x - 2, y)
                p.drawLine(x + 2, y, 21, y)
                p.drawEllipse(QPointF(x, y), 2, 2)
        if k == 11:
            for x, y in ((3, 5), (12, 12), (7, 19)):
                p.drawRoundedRect(QRectF(x, y - 2, 8, 4), 1.4, 1.4)
        p.end()
