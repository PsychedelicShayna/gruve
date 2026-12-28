"""Programs that run beside the window. Ending one never makes the window wait."""
import atexit

from PySide6.QtCore import QCoreApplication, QProcess, QProcessEnvironment, QTimer, Signal

GRACE = 1500  # Milliseconds that one gets to end by itself, if it has not said anything yet.
running = set()  # Also those that have been told to end, until the system says that they are gone.


def end_all():
    """For when the application quits: nothing may outlive it."""
    left = list(running)
    for program in left:
        program.end()
    for program in left:
        if not program.waitForFinished(GRACE):
            program.kill()
            program.waitForFinished(GRACE)
    running.clear()


atexit.register(end_all)


class Program(QProcess):
    """One program, spoken to through its input and output."""
    heard = Signal(bytes)
    gone = Signal()  # It ended, or never started, without being told to.

    def __init__(self, command):
        super().__init__()  # No parent, because Qt waits for a process whose parent goes away.
        self.has_spoken = self.ending = False
        self.grace = QTimer(self, singleShot=True, interval=GRACE)
        self.grace.timeout.connect(self.kill)
        environment = QProcessEnvironment()
        environment.insert('PATH', '/usr/bin')
        self.setProcessEnvironment(environment)
        self.setStandardErrorFile(QProcess.nullDevice())
        self.readyReadStandardOutput.connect(self._hear)
        self.finished.connect(self._leave)
        self.errorOccurred.connect(self._fail)
        if not running:
            QCoreApplication.instance().aboutToQuit.connect(end_all)
        running.add(self)
        self.start(command[0], command[1:])

    def _hear(self):
        data = bytes(self.readAllStandardOutput())
        self.has_spoken = True
        if self.ending:
            self.kill()
        else:
            self.heard.emit(data)

    def _forget(self):
        running.discard(self)

    def _leave(self, *_):
        self.grace.stop()
        QTimer.singleShot(0, self._forget)  # Not now: this is a signal of the object that would be deleted.
        if not self.ending:
            self.ending = True
            self.gone.emit()

    def _fail(self, error):
        if error == QProcess.FailedToStart:
            self._leave()

    def say(self, data):
        if not self.ending:
            self.write(data)

    def end(self, *_):
        """End it now. The system reports later that it is gone.

        A sandbox takes a moment to be set up. Until then it is two processes, and if the first one
        is killed, the second waits for it forever. So one that has not said anything yet is only
        told that nothing more will come, which ends it too.
        """
        self.ending = True
        if self.state() == QProcess.NotRunning:
            self._forget()
        elif self.has_spoken:
            self.kill()
        elif not self.grace.isActive():
            self.closeWriteChannel()
            self.grace.start()

    def end_with(self, owner):
        """End when the owner goes away, also if it is never told to stop."""
        owner.destroyed.connect(self.end)
