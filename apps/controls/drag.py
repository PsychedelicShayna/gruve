"""Move a window by pressing any part of it that does nothing else, and dragging."""
from PySide6.QtCore import QPointF, Qt
from PySide6.QtWidgets import (
    QAbstractButton, QAbstractScrollArea, QAbstractSlider, QAbstractSpinBox, QApplication, QComboBox, QLineEdit,
    QScrollArea, QSplitterHandle, QTabBar,
)

# A disabled control, or a slider with nowhere to go, passes the press on. It is still no place to drag from.
CONTROLS = (QAbstractButton, QAbstractSlider, QAbstractSpinBox, QComboBox, QLineEdit, QSplitterHandle, QTabBar)


def is_control(widget, window):
    """Whether this widget, or one around it, is something to use. Lists, editors and the graph scroll by
    themselves and count too. A plain scroll area is only a page."""
    while widget is not None and widget is not window:
        if isinstance(widget, CONTROLS):
            return True
        if isinstance(widget, QAbstractScrollArea) and not isinstance(widget, QScrollArea):
            return True
        widget = widget.parentWidget()
    return False


class WindowDrag:
    """The window passes on the mouse events that reach it. Qt offers a press to the widget under the
    pointer first and then to each one around it, so only a press that nobody used gets here."""

    def __init__(self, window):
        self.window = window
        self.pressed = None  # Where the pointer went down, on the screen.
        self.origin = None   # Where the window was then, while we move it ourselves.
        self.before = None   # Where the window was before the latest drag.
        self.centre = None   # Where the user put it.

    def press(self, event):
        self.release()
        under = self.window.childAt(event.position().toPoint())
        if event.button() == Qt.LeftButton and not is_control(under, self.window):
            self.pressed = event.globalPosition()

    def move(self, event):
        if self.pressed is None:
            return
        if not event.buttons() & Qt.LeftButton:
            self.release()
            return
        delta = event.globalPosition() - self.pressed
        if self.origin is None:
            if QPointF(delta).manhattanLength() < QApplication.startDragDistance():
                return
            self.before = self.window.pos()
            # The window manager takes over the pointer. i3 ignores this for a tiled window.
            if self.window.windowHandle().startSystemMove():
                self.release()
                return
            self.origin = self.before
        self.window.move(self.origin + delta.toPoint())

    def release(self):
        self.pressed = self.origin = None

    def chosen(self):
        """The centre of the place the user dragged the window to, or None. The window manager reports
        no end of a drag, so look where the window is when somebody asks."""
        if self.before is not None and self.window.pos() != self.before:
            self.centre = self.window.geometry().center()
        self.before = None
        return self.centre
