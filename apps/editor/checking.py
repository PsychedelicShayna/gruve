"""The problems in one text, kept up to date while it changes."""
from dataclasses import dataclass

from PySide6.QtCore import QObject, QTimer, Signal
from PySide6.QtGui import QTextCursor
from shiboken6 import isValid

from .columns import to_byte

PAUSE = 220     # Milliseconds without a change before the text is checked again.
MOST_PROBLEMS = 100
LARGEST_TEXT = 256 * 1024


@dataclass
class Problem:
    cursor: QTextCursor  # Qt moves it along when text is added or removed before it.
    message: str
    is_error: bool

    @property
    def place(self):
        block = self.cursor.document().findBlock(self.cursor.selectionStart())
        return block.blockNumber(), self.cursor.selectionStart() - block.position()


class Checker(QObject):
    problems_changed = Signal()
    state_changed = Signal(str)  # '' for nothing to check, 'checking', 'large', or that of the language server.

    def __init__(self, text, server):
        super().__init__(text)
        self.text, self.server = text, server
        self.name, self.state = None, ''        # What the text is called, if it is to be checked.
        self.address, self.version = None, 0    # What the server calls it, while it has it.
        self.problems = []
        self.timer = QTimer(self, singleShot=True, interval=PAUSE)
        self.timer.timeout.connect(self.check)
        text.changed.connect(self._wait)
        server.found.connect(self._see_problems)
        server.state_changed.connect(self._follow_server)
        mine = vars(self)  # Still there when Qt has deleted this object, as it does together with the editor.
        self.destroyed.connect(lambda: isValid(server) and server.close(mine['address']))

    def _set_state(self, state):
        if state != self.state:
            self.state = state
            self.state_changed.emit(state)

    def _follow_server(self, state):
        if self.address:
            self._set_state('checking' if state == 'ready' else state)

    def _wait(self, *_):
        if self.name is not None:
            self.timer.start()

    def _set_problems(self, problems):
        if problems or self.problems:
            self.problems = problems
            self.problems_changed.emit()

    def _withdraw(self, state):
        """Take the text back from the server, with all that it found."""
        self.timer.stop()
        if self.address:
            self.server.close(self.address)
            self.address = None
        self._set_problems([])
        self._set_state(state)

    def check(self):
        """Send the text now, without waiting for a pause. Whether it can be checked at all."""
        self.timer.stop()
        if self.name is None or self.server.state == 'missing':
            return False
        text, before = '\n'.join(self.text.lines), (self.address, self.version)
        if len(text) > LARGEST_TEXT:
            self._withdraw('large')
            return False
        if self.address:
            self.version = self.server.change(self.address, text)
        else:
            self.address, self.version = self.server.open(self.name, text), 1
        if (self.address, self.version) != before:
            self._set_state('checking' if self.server.state == 'ready' else self.server.state)
        return True

    def open(self, name):
        """Check the text that is there now under this name, and keep doing so."""
        self.close()
        self.name = name
        if not self.check() and self.server.state == 'missing':
            self._set_state('missing')

    def close(self):
        self.name = None
        self._withdraw('')

    def _see_problems(self, address, version, found):
        if address != self.address or version != self.version or self.timer.isActive():
            return
        problems = []
        for item in found[:MOST_PROBLEMS]:
            start, end = (self.text.find_position(place['line'], place['character'])
                          for place in (item['range']['start'], item['range']['end']))
            cursor = QTextCursor(self.text.document)
            cursor.setPosition(start)
            cursor.setPosition(end, QTextCursor.KeepAnchor)
            if start == end:  # Something is missing there. The mark has to be on something.
                cursor.movePosition(QTextCursor.NextCharacter, QTextCursor.KeepAnchor)
            problems.append(Problem(cursor, item['message'], item.get('severity', 1) == 1))
        self._set_problems(sorted(problems, key=lambda problem: problem.cursor.selectionStart()))
        self._set_state('ready')

    def describe(self):
        """The problems as Neovim takes them."""
        described = []
        for problem in self.problems:
            row, column = problem.place
            line = self.text.lines[row]
            end = min(column + problem.cursor.selectionEnd() - problem.cursor.selectionStart(), len(line))
            described.append({'lnum': row, 'col': to_byte(line, column), 'end_lnum': row, 'end_col': to_byte(line, end),
                              'severity': 1 if problem.is_error else 2, 'message': problem.message})
        return described

    def complete(self, row, column, done):
        if self.check():
            self.server.complete(self.address, row, column, done)
        else:
            done(None)
