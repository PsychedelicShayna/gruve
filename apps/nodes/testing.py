"""What the tests of the window share: the window on real files, and a hand on its mouse and keys."""
from pathlib import Path
import tempfile

from ..editor.testing import QtCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

from ...shape.nodes.dictation import Dictation
from ...shape.nodes.shelf import Shelf
from ..editor.drive import wait
from .window import Window

SOURCE = '''from gruve import *


@node
def main(said):
    """Tidies it."""
    return (
        tidy := unstumble(said),
        paste(tidy),
    )[-1]
'''
NAMES = '''from gruve import *


@node
def fix(said):
    """Corrects names."""
    return said.replace("jason", "JSON")
'''


class WindowCase(QtCase):
    """A folder with a graph, a Python file and a text in it, and a GRUVE to dictate with that is made up."""
    source = SOURCE

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name) / 'mine'
        self.gruve = Path(folder.name) / 'gruve'
        (self.gruve / 'presets').mkdir(parents=True)
        self.home.mkdir()
        self.fill()
        self.window = window = Window(Shelf(self.home), Dictation(self.gruve))
        self.addCleanup(self.close)
        window.resize(1500, 900)
        window.show()
        main = self.home / 'main.py'
        window.open(main) if main.exists() else window.open_something()
        self.canvas, self.bench = window.canvas, window.bench
        QApplication.processEvents()
        if window.levels:
            self.canvas.fit(at_once=True)

    def fill(self):
        for name, text in (('main.py', self.source), ('words/names.py', NAMES), ('prompts/short.md', 'Be short.')):
            (self.home / name).parent.mkdir(parents=True, exist_ok=True)
            (self.home / name).write_text(text)

    def close(self):
        self.window.may_close = True
        self.window.source.editor.dispose()
        self.window.close()
        self.window.deleteLater()
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)

    @property
    def text(self):
        return self.canvas.document.text

    @property
    def body(self):
        """The rows of the tuple, as they are written."""
        rows = self.text.split('\n')
        return [row.strip() for row in rows[rows.index('    return (') + 1:rows.index('    )[-1]')]]

    def at(self, id, spot='body', name='', end=None):
        """A point of the window over some part of a piece."""
        piece = self.canvas.pieces[id]
        point = {'out': lambda: piece.output_point(name), 'in': lambda: piece.input_point(name, end),
                 'body': lambda: QPointF(piece.width / 2, 16)}[spot]()
        if spot == 'value':
            point = QPointF(piece.width / 2, next(row.y for row in piece.rows if row.name == name) + 12)
        return self.canvas.mapFromScene(piece.pos() + point)

    def drag(self, start, end):
        view = self.canvas.viewport()
        QTest.mousePress(view, Qt.LeftButton, Qt.NoModifier, start)
        for step in 1, 2, 3:
            QTest.mouseMove(view, start + (end - start) * step / 3)
            QApplication.processEvents()
        QTest.mouseRelease(view, Qt.LeftButton, Qt.NoModifier, end)
        QApplication.processEvents()

    def click(self, point, twice=False):
        act = QTest.mouseDClick if twice else QTest.mouseClick
        act(self.canvas.viewport(), Qt.LeftButton, Qt.NoModifier, point)
        QApplication.processEvents()

    def press(self, key, held=Qt.NoModifier, on=None):
        QTest.keyClick(on or self.canvas, key, held)
        QApplication.processEvents()

    def find_empty(self):
        """A point of the canvas with nothing near it."""
        return QPoint(60, 60)

    def run_it(self, said='um so jason works'):
        self.bench.words.setPlainText(said)
        self.bench.start()
        wait(lambda: not self.bench.is_running, 20, 'the run')


