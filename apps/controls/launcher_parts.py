"""What the menu shares with the pipeline pages. Keep it small, because the menu opens from a hotkey."""
from importlib import import_module

from PySide6.QtCore import QFileSystemWatcher, QPointF, QRectF, QTimer
from PySide6.QtGui import QPainter

from .art import Glyph
from .theme import pen


def later(module, name):
    """A page whose code loads when it is first opened."""
    def page(shell, *args):
        return getattr(import_module(f".{module}", __package__), name)(shell, *args)
    return page


class Watch(QTimer):
    """Notice the bar, the command line or a file manager changing the same selection."""

    def __init__(self, page, changed):
        super().__init__(page, singleShot=True, interval=140)
        self.timeout.connect(changed)
        home = page.home
        self.files = QFileSystemWatcher([str(p) for p in (home.root, home.presets) if p.is_dir()], self)
        self.files.directoryChanged.connect(lambda _: self.start())


class Icon(Glyph):
    """Three more line icons in the menu's style."""

    def paintEvent(self, event):
        if isinstance(self.kind, int):
            return super().paintEvent(event)
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        p.setPen(pen("#9dacc0", 1.55))
        if self.kind == "studio":
            p.drawRoundedRect(QRectF(2, 4, 19, 16), 3, 3)
            p.drawLine(8, 4, 8, 20)
            p.drawLine(12, 9, 17, 9)
            p.drawLine(12, 14, 17, 14)
        elif self.kind == "privacy":
            p.drawRoundedRect(QRectF(4, 10, 15, 11), 2.5, 2.5)
            p.drawArc(QRectF(7, 3, 9, 13), 0, 180 * 16)
            p.drawLine(QPointF(11.5, 14), QPointF(11.5, 17))
        elif self.kind == "key":
            p.drawEllipse(QPointF(7, 12), 4.2, 4.2)
            p.drawLine(QPointF(11.2, 12), QPointF(21, 12))
            p.drawLine(QPointF(20, 12), QPointF(20, 16))
            p.drawLine(QPointF(16, 12), QPointF(16, 15))
        p.end()
