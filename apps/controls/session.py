"""A subscriber for as long as the dialog is open. No polling for microphone state."""
import asyncio
from contextlib import suppress
import json
import threading

from PySide6.QtCore import QObject, QTimer, Signal, Slot, Qt
from PySide6.QtNetwork import QLocalSocket
from shiboken6 import isValid

from ...core.control import request
from ...service.history import History


class Trial:
    """Cancel an async operation even when the user leaves mid-test."""
    def __init__(self):
        self.cancelled = threading.Event()
        self.worker = None

    def cancel(self):
        if self.cancelled.is_set():
            return
        self.cancelled.set()
        if worker := self.worker:
            with suppress(RuntimeError):  # The event loop may already be closed.
                worker.get_loop().call_soon_threadsafe(worker.cancel)

    def run(self, operation, *args):
        async def work():
            self.worker = asyncio.current_task()
            try:
                if not self.cancelled.is_set():
                    return await operation(*args)
            finally:
                self.worker = None
        try:
            return asyncio.run(work())
        except asyncio.CancelledError:
            return None


class Session(QObject):
    changed = Signal(dict)
    saved = Signal()
    results = Signal(list)
    warning = Signal(str)
    completed = Signal(str)
    _result = Signal(int, object, str)

    def __init__(self, home, runtime, state, config=None):
        super().__init__()
        self.home, self.runtime, self.state = home, runtime, state
        self.config = config or home.root / "config.toml"
        self.history = History(state)
        self.data, self.entries = {}, []
        self._jobs, self._serial = {}, 0
        self.changes = {}
        self._result.connect(self._finished, Qt.QueuedConnection)
        self.socket = QLocalSocket(self)
        self.socket.connected.connect(self._connected)
        self.socket.readyRead.connect(self._read)
        self.socket.errorOccurred.connect(self._disconnected)
        self.socket.disconnected.connect(self._disconnected)
        self.reconnect = QTimer(self, singleShot=True, interval=2000)
        self.reconnect.timeout.connect(self.connect_service)
        self.reload = QTimer(self, singleShot=True, interval=60)
        self.reload.timeout.connect(self.read_history)
        self._reading = False
        self._again = False
        self._closed = False

    def start(self):
        self.connect_service()

    def connect_service(self):
        if self.socket.state() == QLocalSocket.UnconnectedState:
            self.socket.connectToServer(str(self.runtime / "control.sock"))

    def _connected(self):
        self.reconnect.stop()
        self.socket.write(b'{"command":"subscribe"}\n')

    def _disconnected(self, *_):
        if self._closed:
            return
        if self.data:
            self.data = {}
            self.changed.emit({})
        self.reconnect.start()

    def _read(self):
        latest = None
        while self.socket.canReadLine():
            try:
                value = json.loads(bytes(self.socket.readLine()))
                if isinstance(value, dict) and isinstance(value.get("state"), str):
                    latest = value
            except ValueError:
                continue
        if latest is not None:
            self.data = latest
            self.changed.emit(latest)
            if not self.reload.isActive():
                self.reload.start()

    def read_history(self):
        if self._reading:
            self._again = True
            return
        self._reading = True

        def finish(entries):
            self.entries = entries
            self.results.emit(entries)

        def reset():
            self._reading = False
            if self._again:
                self._again = False
                self.reload.start()

        self.run(self.history.recent, finish, finally_=reset)

    def command(self, message, done=None, **kwargs):
        runtime = self.runtime
        timeout = None if message.get("command") == "apply-pipeline" else 12
        self.run(lambda: request(runtime, message, connect=1, reply=timeout), done, **kwargs)

    def run(self, task, done=None, *, owner=None, button=None, finally_=None, failed=None, change=None,
            finish_on_close=False):
        """Keep slow voice services and clipboard owners off the Qt event loop."""
        if self._closed:
            return
        if change and change in self.changes.values():
            self.warning.emit(f"{change} is already in progress.")
            if finally_:
                finally_()
            return
        self._serial += 1
        key = self._serial
        if change:
            self.changes[key] = change
        if button is not None:
            button.setEnabled(False)
        self._jobs[key] = (owner, button, done, finally_, failed)

        def execute():
            try:
                value, error = task(), ""
            except Exception as exc:
                value, error = None, str(exc) or type(exc).__name__
            if not self._closed and isValid(self):
                self._result.emit(key, value, error)

        threading.Thread(target=execute, daemon=not finish_on_close, name="GRUVE menu").start()

    @Slot(int, object, str)
    def _finished(self, key, value, error):
        if key not in self._jobs:
            return
        owner, button, done, cleanup, failed = self._jobs.pop(key)
        change = self.changes.pop(key, None)
        if button is not None and isValid(button):
            button.setEnabled(True)
        if owner is not None and (not isValid(owner) or owner.departed):
            if change:
                if error:
                    self.warning.emit(f"{change} · {error}")
                else:
                    self.saved.emit()
                    self.completed.emit(f"{change} · Done")
            return  # The user left this page while the request was in flight.
        try:
            if error:
                (failed or self.warning.emit)(error)
            elif done:
                done(value)
        finally:
            if cleanup and (owner is None or (isValid(owner) and not owner.departed)):
                cleanup()

    def close(self):
        self._closed = True
        self.reconnect.stop()
        self.reload.stop()
        self.socket.abort()
        self._jobs.clear()
