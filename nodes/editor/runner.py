"""Run words through a post-processor in a worker, and tell what comes back."""
import json
import signal
import sys

from PySide6.QtCore import QObject, QProcess, QProcessEnvironment, Signal

from gruve.core.paths import python_path
from gruve.core.process import Started


class Runner(QObject):
    heard = Signal(object)   # One event of the run.
    ended = Signal()

    def __init__(self, parent):
        super().__init__(parent)
        self.process, self.worker, self.rest, self.is_done = None, None, b"", True

    @property
    def is_running(self):
        return self.process is not None

    def start(self, request):
        """Begin a run. One that is still going is stopped first."""
        self.stop()
        self.rest, self.is_done = b"", False
        self.process = process = QProcess(self)
        environment = QProcessEnvironment.systemEnvironment()
        environment.insert("PYTHONPATH", python_path())
        environment.insert("PYTHONDONTWRITEBYTECODE", "1")
        process.setProcessEnvironment(environment)
        process.readyReadStandardOutput.connect(lambda: self._read(process))
        process.finished.connect(lambda *_: self._finish(process))
        process.errorOccurred.connect(lambda error: error == QProcess.FailedToStart and self._finish(process))
        process.start(sys.executable, ["-P", "-m", "gruve.nodes.worker"])
        number = process.processId()
        self.worker = Started(number) if number else None  # Without a number it did not start, and that was told.
        process.write(json.dumps({**request, "alone": True}).encode())
        process.closeWriteChannel()

    def _read(self, process):
        if process is not self.process:
            return
        *lines, self.rest = (self.rest + process.readAllStandardOutput().data()).split(b"\n")
        for line in lines:
            event = json.loads(line)
            self.is_done |= event["event"] == "done"
            self.heard.emit(event)

    def _finish(self, process):
        if process is not self.process:
            return
        self._read(process)
        said = process.readAllStandardError().data().decode(errors="replace").strip()
        self.process = None
        process.deleteLater()
        if not self.is_done:
            self.is_done = True
            why = said.splitlines()[-1] if said else "The run ended by itself."
            self.heard.emit({"event": "done", "ms": 0, "state": "failed", "paste": None, "returned": None, "why": why,
                             "file": "", "line": 0, "node": ""})
        self.ended.emit()

    def stop(self):
        """End the run and every program that its nodes started."""
        process, self.process = self.process, None
        if not process:
            return
        try:
            self.worker.send_group(signal.SIGKILL)
        except ProcessLookupError:  # It has no group of its own yet, or is gone.
            process.kill()
        process.waitForFinished(1000)
        process.deleteLater()
        self.ended.emit()
