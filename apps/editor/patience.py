"""Know when Neovim has carried out every key, when it waits for another one, and when it is stuck."""
from PySide6.QtCore import QObject, QTimer, Signal

NOTICE, DOUBT, GIVE_UP = 1000, 400, 7000  # Milliseconds without an answer, each after the one before.


class Patience(QObject):
    settled = Signal()    # Everything that was sent has been carried out.
    busy = Signal(bool)
    stuck = Signal()

    def __init__(self, neovim, parent):
        super().__init__(parent)
        self.neovim = neovim
        self.asked = self.again = self.is_busy = False
        self.then = None  # What to do when the time is up.
        self.timer = QTimer(self, singleShot=True)
        self.timer.timeout.connect(lambda: self.then())

    def _wait(self, milliseconds, then):
        self.then = then
        self.timer.start(milliseconds)

    def _set_busy(self, busy):
        if busy != self.is_busy:
            self.is_busy = busy
            self.busy.emit(busy)

    def _see_mode(self, mode):
        # This one is answered even between two keys of a command, but not in the middle of work.
        if mode and mode['blocking'] and self.asked:
            self.timer.stop()
            self._set_busy(False)

    def _look_closer(self):
        self.neovim.request('nvim_get_mode', done=self._see_mode)
        self._wait(DOUBT, self._admit)

    def _admit(self):
        self._set_busy(True)
        self._wait(GIVE_UP, self.stuck.emit)

    def _see_answer(self, _):
        self.asked = False
        self.timer.stop()
        self._set_busy(False)
        if self.again:
            self.watch()
        else:
            self.settled.emit()

    def watch(self):
        """Something was sent. Neovim answers the question in here after it, unless it needs another key first."""
        if self.asked:
            self.again = True
            if not self.timer.isActive():
                self._wait(NOTICE, self._look_closer)
            return
        self.asked, self.again = True, False
        self.neovim.run('return Editor.is_done()', done=self._see_answer)
        self._wait(NOTICE, self._look_closer)

    def note_question(self):
        """Neovim asked something itself. It answers us while it waits for that, in the middle of a key."""
        self.again = self.again or self.asked

    def stop(self):
        self.timer.stop()
        self._set_busy(False)
