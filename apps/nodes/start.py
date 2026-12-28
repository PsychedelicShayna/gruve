"""What an empty folder shows: what a post-processor is, and three ways to get a first one."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QHBoxLayout, QLabel, QPushButton, QVBoxLayout, QWidget

from ...shape.nodes.shelf import LIBRARY
from . import look


class Start(QWidget):
    make_wanted = Signal(str, object)  # 'graph' or '.py', and the button.
    copy_wanted = Signal(object)       # An example.

    def __init__(self, shelf, parent=None):
        super().__init__(parent)
        outer = QHBoxLayout(self)
        outer.addStretch(1)
        page = QWidget()
        page.setFixedWidth(600)
        outer.addWidget(page)
        outer.addStretch(1)
        box = QVBoxLayout(page)
        box.setSpacing(8)
        box.addStretch(2)
        title = QLabel('Make your first post-processor')
        title.setFont(look.sans(24, 600))
        title.setStyleSheet('font-size: 24px')
        box.addWidget(title)
        self._say(box, 'It gets what you said, and gives back what should go into your window. Each one is a Python '
                       'file in your folder, and a graph is another way to see and write that file.')
        box.addSpacing(10)
        row = QHBoxLayout()
        row.setSpacing(10)
        for text, kind, name, note in (
            ('New graph…', 'graph', 'go', 'Put steps together on a canvas'),
            ('New Python file…', '.py', '', 'Write one function: words in, words out'),
        ):
            column = QVBoxLayout()
            button = QPushButton(text, objectName=name)
            button.clicked.connect(lambda _=False, kind=kind, button=button: self.make_wanted.emit(kind, button))
            column.addWidget(button)
            self._say(column, note, 13)
            row.addLayout(column, 1)
        box.addLayout(row)
        box.addSpacing(18)
        self._say(box, 'Or begin with a copy of an example, and change that:')
        for path in sorted((LIBRARY / 'examples').glob('*.py')):
            face = shelf.faces(path)[path.stem]
            line = QHBoxLayout()
            button = QPushButton(path.name, objectName='quiet')
            button.setStyleSheet('text-align: left')
            button.setFixedWidth(180)
            button.clicked.connect(lambda _=False, path=path: self.copy_wanted.emit(path))
            line.addWidget(button)
            self._say(line, face.headline, 13)
            box.addLayout(line)
        box.addStretch(3)

    @staticmethod
    def _say(box, text, size=15):
        words = QLabel(text, wordWrap=True)
        words.setStyleSheet(f'color: {look.MUTED}; font-size: {size}px')
        words.setAlignment(Qt.AlignLeft | Qt.AlignVCenter)
        box.addWidget(words, 1)
