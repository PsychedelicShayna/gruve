"""The whole window in a test, without a screen, on a folder of its own."""
from argparse import Namespace
import os
from pathlib import Path
import tempfile
from unittest.mock import patch

from gruve.apps.editor import language_server
from gruve.apps.editor.drive import find_keys, wait
from gruve.apps.editor.testing import QtCase
from gruve.nodes.testing import FolderCase

from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
from PySide6.QtGui import QKeyEvent, QMouseEvent, QWheelEvent
from PySide6.QtWidgets import QApplication, QLabel, QLineEdit, QMenu, QPushButton


def press(widget, keys):
    """Press keys as the editor's tests write them: `ciwname<Esc>`, `<C-z>`."""
    for code, held, text in find_keys(keys):
        for kind in (QEvent.ShortcutOverride, QEvent.KeyPress, QEvent.KeyRelease):
            QApplication.sendEvent(widget, QKeyEvent(kind, code, held, text))


def send_mouse(widget, kind, point, button=Qt.LeftButton, held=None):
    point = QPointF(point)
    QApplication.sendEvent(widget, QMouseEvent(kind, point, QPointF(widget.mapToGlobal(point.toPoint())), button,
                                               button if held is None else held, Qt.NoModifier))


def click(widget, point, button=Qt.LeftButton):
    send_mouse(widget, QEvent.MouseButtonPress, point, button)
    send_mouse(widget, QEvent.MouseButtonRelease, point, button, held=Qt.NoButton)


def drag(widget, start, end):
    start, end = QPointF(start), QPointF(end)
    send_mouse(widget, QEvent.MouseButtonPress, start)
    for part in (.1, .5, 1):
        send_mouse(widget, QEvent.MouseMove, start + (end - start) * part)
    send_mouse(widget, QEvent.MouseButtonRelease, end, held=Qt.NoButton)


def turn_wheel(widget, notches, held=Qt.NoModifier):
    """Turn the wheel over the middle of a widget: up, or down if `notches` is negative."""
    middle = QPointF(widget.rect().center())
    QApplication.sendEvent(widget, QWheelEvent(middle, QPointF(widget.mapToGlobal(middle.toPoint())), QPoint(),
                                               QPoint(0, 120 * notches), Qt.NoButton, held, Qt.NoScrollPhase, False))


class WindowCase(FolderCase, QtCase):
    def setUp(self):
        super().setUp()
        private = tempfile.TemporaryDirectory(prefix="gruve-nodes-")
        self.addCleanup(private.cleanup)
        self.private = Path(private.name)
        for replacement in (patch.dict(os.environ, XDG_STATE_HOME=str(self.private / "state")),
                            patch.object(language_server, "find_missing", lambda *_: ["pyright"])):
            replacement.start()
            self.addCleanup(replacement.stop)

    def start(self, file=None):
        from .window import Window
        presets = getattr(self, "presets", self.private / "presets")  # A DictationCase has some.
        options = Namespace(home=self.home, gruve_presets=presets, file=file and Path(file))
        self.window = window = Window(options)
        self.addCleanup(self.leave, window)
        for timer in (window.buffers.soon, window.soon, window.counting):
            timer.setInterval(1)  # Nobody is typing here who should not be disturbed.
        window.show()
        self.canvas, self.wiring = window.canvas, window.wiring
        self.settle()
        return window

    @staticmethod
    def leave(window):
        window.is_leaving = True
        window.close()
        window.deleteLater()
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)

    def settle(self):
        """Wait until every text and everything that is drawn from it is up to date."""
        window, done = self.window, []
        window.buffers.settle(lambda: done.append(True))
        wait(lambda: done, what="settling the texts")
        wait(lambda: not any(buffer.moves for buffer in window.buffers.open_ones.values()), what="moving the cursor")
        QApplication.processEvents()
        for timer in (window.buffers.soon, window.soon, window.counting, window.trying.redraw):
            wait(lambda timer=timer: not timer.isActive(), what="drawing")

    # What a person does ----------------------------------------------------------------------

    def find_widget(self, name, kind=QPushButton):
        """The visible button, field or label with this name."""
        found = [widget for widget in self.window.findChildren(kind)
                 if widget.accessibleName() == name and widget.isVisible()]
        self.assertTrue(found, f"there is no {name!r}")
        return found[0]

    def push(self, name):
        self.find_widget(name).click()
        self.settle()

    def answer(self, text=None, button=None):
        """Fill in the question that is asked, and press Enter or a button."""
        if text is not None:
            self.find_widget("Name", QLineEdit).setText(text)
        self.push(button or self.window.root.findChildren(QPushButton, "Cancel")[0].parent().findChildren(
            QPushButton)[-1].accessibleName())

    def read_label(self, name):
        return self.find_widget(name, QLabel).text()

    def choose(self, menu, *titles):
        """Click through a menu by the texts of its rows."""
        for title in titles[:-1]:
            menu = next(action for action in menu.actions() if action.text() == title).menu()
        action = next((action for action in menu.actions() if action.text() == titles[-1]), None)
        self.assertTrue(action and action.isEnabled(), [action.text() for action in menu.actions()])
        action.trigger()
        self.settle()

    def find_menu(self):
        wait(lambda: any(isinstance(one, QMenu) and one.isVisible() for one in QApplication.topLevelWidgets()),
             what="a menu")
        return next(one for one in QApplication.topLevelWidgets() if isinstance(one, QMenu) and one.isVisible())

    def quick_add(self, typed):
        """Type into the quick add, and take its first row."""
        self.assertTrue(self.window.quick_add.isVisible(), self.window.drawing.said)
        self.window.quick_add.field.setText(typed)
        self.window.quick_add.pick()
        self.settle()

    def type(self, keys):
        """Press keys in the source."""
        press(self.window.source.editor.surface, keys)
        self.settle()

    # Places on the canvas --------------------------------------------------------------------

    def find_middle(self, id):
        card = self.canvas.cards[id]
        return self.canvas.to_view(self.canvas.places[id] + QPointF(card.width / 2, 16))

    def find_out(self, id, slot=None):
        return self.canvas.to_view(self.canvas.places[id] + self.canvas.cards[id].outs[slot])

    def find_in(self, id, port):
        return self.canvas.to_view(self.canvas.places[id] + self.canvas.cards[id].ins[port])

    # What is there now -----------------------------------------------------------------------

    def read(self, path="notes.py"):
        """A text as it is in the window, saved or not."""
        return self.window.folder.read(path)

    def read_body(self, path="notes.py", graph="process"):
        """The lines of a graph, without the places of its nodes."""
        lines = self.read(path).split(f"def {graph}(")[1].splitlines()[1:]
        body = []
        for line in lines:
            if line and not line.startswith("    "):
                break
            body.append(line.strip())
        return [line for line in body if line]
