"""A person at the keyboard, for tests and measurements.

Keys are written as in Vim's help: `ciwname<Esc>`, `<C-d>`, `<C-S-c>`, `<F8>`. They are pressed as
events of the widget, so they take the same way as real ones.
"""
import re
import time

from PySide6.QtCore import QEvent, Qt, QTimer
from PySide6.QtGui import QInputMethodEvent, QKeyEvent
from PySide6.QtWidgets import QApplication

from .editor import CodeEditor

NAMED = {
    'Esc': (Qt.Key_Escape, '\x1b'), 'CR': (Qt.Key_Return, '\r'), 'BS': (Qt.Key_Backspace, '\b'),
    'Tab': (Qt.Key_Tab, '\t'), 'Del': (Qt.Key_Delete, '\x7f'), 'Space': (Qt.Key_Space, ' '), 'lt': (Qt.Key_Less, '<'),
    'Up': (Qt.Key_Up, ''), 'Down': (Qt.Key_Down, ''), 'Left': (Qt.Key_Left, ''), 'Right': (Qt.Key_Right, ''),
    'Home': (Qt.Key_Home, ''), 'End': (Qt.Key_End, ''), 'Insert': (Qt.Key_Insert, ''),
    'PageUp': (Qt.Key_PageUp, ''), 'PageDown': (Qt.Key_PageDown, ''),
    **{f'F{number}': (Qt.Key(Qt.Key_F1 + number - 1), '') for number in range(1, 13)},
}
HELD = {'C': Qt.ControlModifier, 'S': Qt.ShiftModifier, 'A': Qt.AltModifier}


def wait(is_done, seconds=10, what='that'):
    """Let the window work until something is so."""
    until = time.monotonic() + seconds
    while not is_done():
        QApplication.processEvents()
        time.sleep(.0002)
        if time.monotonic() > until:
            raise TimeoutError(f'{what} did not happen within {seconds} s')


def find_keys(keys):
    """Each key as Qt knows it: the key, what is held, and the text it stands for."""
    for name, char in re.findall(r'<((?:[CSA]-)*(?:\w+|[^\s\w>]))>|(.)', keys, re.S):
        if not name:
            code = Qt.Key(ord(char.upper())) if char.isascii() else Qt.Key(0)
            yield code, Qt.ShiftModifier if char.isupper() else Qt.NoModifier, char
            continue
        *holding, last = name.split('-') if not name.endswith('--') else [*name[:-2].split('-'), '-']
        held = Qt.NoModifier
        for modifier in holding:
            held |= HELD[modifier]
        code, text = NAMED.get(last) or (Qt.Key(ord(last.upper())), last)
        if last == 'Tab' and held & Qt.ShiftModifier:
            code = Qt.Key_Backtab
        if held & Qt.ControlModifier:
            text = chr(ord(last.upper()) & 31) if len(last) == 1 else ''
        yield code, held, text


class Heartbeat(QTimer):
    """Notes the longest time for which the window could not do anything."""

    def __init__(self):
        super().__init__(interval=1)
        self.last, self.longest = time.perf_counter(), 0
        self.timeout.connect(self.beat)
        self.start()

    def beat(self):
        now = time.perf_counter()
        self.longest, self.last = max(self.longest, now - self.last), now


class Driver:
    """One editor in a window of its own."""

    def __init__(self, text='', language='python', name='text', *, services=None, vim=True, size=(860, 520), **options):
        self.editor = CodeEditor(services, vim=vim)
        self.surface, self.session = self.editor.surface, self.editor.session
        self.said = []
        self.session.said.connect(lambda message, kind: self.said.append(message))
        self.session.refused.connect(self.said.append)
        self.editor.resize(*size)
        self.editor.open(text, language, name, **options)
        self.editor.show()
        self.editor.setFocus()
        self.settle()

    def settle(self, seconds=10):
        """Wait until every key has been carried out and is on screen."""
        wait(lambda: self.session.is_settled or not self.session.neovim, seconds, 'carrying out the keys')
        if self.session.neovim:  # The command line and messages can still be on their way.
            shown = []
            self.session.neovim.run('vim.api.nvim__redraw({ flush = true })', done=shown.append)
            wait(lambda: shown or not self.session.neovim)
        wait(lambda: not self.editor.refresh.isActive())
        if self.session.neovim and self.session.neovim.complaints:
            raise AssertionError(self.session.neovim.complaints)

    def let_work(self):
        """Let the window work once, as it does between two events."""
        QApplication.processEvents()

    def press(self, keys):
        """Press keys without waiting for what they do."""
        for code, held, text in find_keys(keys):
            for kind in (QEvent.ShortcutOverride, QEvent.KeyPress, QEvent.KeyRelease):
                QApplication.sendEvent(self.surface, QKeyEvent(kind, code, held, text))

    def type(self, keys):
        """Press keys, wait, and return the text."""
        self.press(keys)
        self.settle()
        return self.editor.text()

    def compose(self, unfinished='', finished=''):
        """What an input method sends: the word it is working on, or one that is done."""
        event = QInputMethodEvent(unfinished, [])
        event.setCommitString(finished)
        QApplication.sendEvent(self.surface, event)

    @property
    def place(self):
        """The line and column of the caret."""
        return self.surface.find_caret_place()

    @property
    def top(self):
        """The first line on screen."""
        return self.surface.view.find_top().number

    def close(self):
        self.editor.dispose()
        self.editor.deleteLater()
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)
