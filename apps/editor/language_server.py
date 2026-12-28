"""Pyright, which finds problems in Python and completes names. One serves all editors of a window.

It runs shut in and knows only the texts that it is given (sandbox.py). It starts with the first
text, ends some time after the last one is closed, and is never waited for.
"""
import json
import re
import time

from PySide6.QtCore import QObject, QTimer, Signal

from .processes import Program
from .sandbox import BUBBLEWRAP, LIBRARIES, PYRIGHT, enclose, find_missing

LARGEST_ANSWER = 16 * 1024 * 1024
STARTING, IDLE, PAUSE = 20_000, 5 * 60_000, 1000  # Milliseconds: to start in, to be kept unused, before a restart.
RESTARTS, WITHIN = 3, 120  # So many in so many seconds, and it is given up until the next text is opened.
START = 'initialize'


def frame(message):
    data = json.dumps({'jsonrpc': '2.0', **message}, ensure_ascii=False).encode()
    return b'Content-Length: %d\r\n\r\n%b' % (len(data), data)


class Messages:
    """Cuts a stream into messages."""

    def __init__(self):
        self.buffer = bytearray()

    def feed(self, data):
        self.buffer += data
        while (end := self.buffer.find(b'\r\n\r\n')) != -1:
            size = re.search(rb'(?im)^Content-Length:\s*(\d+)\s*$', self.buffer[:end])
            if not size or int(size[1]) > LARGEST_ANSWER:
                raise ValueError('not a language server')
            stop = end + 4 + int(size[1])
            if len(self.buffer) < stop:
                return
            message = json.loads(self.buffer[end + 4:stop])
            del self.buffer[:stop]
            yield message


class LanguageServer(QObject):
    state_changed = Signal(str)       # 'starting', 'ready', 'stopped', 'failed' or 'missing'
    found = Signal(str, int, object)  # Which text, which version of it, and its problems.

    def __init__(self, libraries=None, parent=None):
        """The texts can import the libraries, which are {name: folder or file}. They are only ever read."""
        super().__init__(parent)
        self.libraries = libraries or {}
        self.state = 'missing' if find_missing(PYRIGHT, BUBBLEWRAP) else 'stopped'
        self.program = self.messages = None
        self.texts = {}    # Address of each open text to its version and content.
        self.number, self.waiting = 0, {}
        self.failures = []  # When it ended by itself lately.
        self.deadline = QTimer(self, singleShot=True, interval=STARTING)
        self.deadline.timeout.connect(self._fail)
        self.idle = QTimer(self, singleShot=True, interval=IDLE)
        self.idle.timeout.connect(self.stop)
        self.pause = QTimer(self, singleShot=True, interval=PAUSE)
        self.pause.timeout.connect(self._start)

    # The program -------------------------------------------------------------------------

    def _set_state(self, state):
        if state != self.state:
            self.state = state
            self.state_changed.emit(state)

    def _start(self):
        if self.program or self.state == 'missing' or not self.texts:
            return
        self.messages = Messages()
        self.program = Program(enclose(PYRIGHT, '--stdio', folder='/draft', libraries=self.libraries))
        self.program.end_with(self)
        self.program.heard.connect(self._hear)
        self.program.gone.connect(self._fail)
        self.deadline.start()
        self._set_state('starting')
        self._ask(START, {
            'processId': None, 'rootUri': 'file:///draft',
            'workspaceFolders': [{'name': 'draft', 'uri': 'file:///draft'}],
            'capabilities': {
                'workspace': {'configuration': True},
                'textDocument': {'publishDiagnostics': {'versionSupport': True}},
            },
        }, self._see_start)

    def _see_start(self, answer):
        if answer is None:
            if self.program:  # Otherwise it has ended before it was ready, and that is being taken care of.
                self._fail()
            return
        self.deadline.stop()
        self._tell('initialized', {})
        self._set_state('ready')
        for address in self.texts:
            self._send_text(address)

    def _end(self):
        self.deadline.stop()
        if self.program:
            self.program.end()
            self.program = None
        waiting, self.waiting = self.waiting, {}
        for done in waiting.values():
            done(None)

    def _fail(self):
        """It ended by itself, or talks nonsense. Try again a few times."""
        self._end()
        now = time.monotonic()
        self.failures = [moment for moment in self.failures if now - moment < WITHIN] + [now]
        if len(self.failures) > RESTARTS:
            self._set_state('failed')
        else:
            self._set_state('stopped')
            self.pause.start()

    def stop(self):
        """End it. The next text starts it again."""
        self.idle.stop()
        self.pause.stop()
        self._end()
        if self.state in ('starting', 'ready'):
            self._set_state('stopped')

    # Messages ----------------------------------------------------------------------------

    def _tell(self, method, content):
        self.program.say(frame({'method': method, 'params': content}))

    def _ask(self, method, content, done):
        self.number += 1
        if method != START and self.state != 'ready':
            done(None)
            return
        self.waiting[self.number] = done
        self.program.say(frame({'id': self.number, 'method': method, 'params': content}))

    def _configure(self, item):
        paths = [LIBRARIES] if self.libraries else []
        analysis = {'extraPaths': paths, 'diagnosticMode': 'openFilesOnly', 'autoSearchPaths': False}
        return {'python': {'analysis': analysis}, 'python.analysis': analysis}.get(item.get('section'), {})

    def _receive(self, message):
        method, number, content = message.get('method'), message.get('id'), message.get('params')
        if method and number is not None:
            asks_for_settings = method == 'workspace/configuration'
            answer = [self._configure(item) for item in content['items']] if asks_for_settings else None
            self.program.say(frame({'id': number, 'result': answer}))
        elif method == 'textDocument/publishDiagnostics':
            version, _ = self.texts.get(content['uri'], (None, ''))
            if version and content.get('version') == version:
                self.found.emit(content['uri'], version, content['diagnostics'])
        elif done := self.waiting.pop(number, None):
            done(message.get('result'))

    def _hear(self, data):
        try:
            for message in self.messages.feed(data):
                self._receive(message)
                if not self.program:
                    return
        except (ValueError, LookupError, TypeError, AttributeError):
            self._fail()

    # Texts -------------------------------------------------------------------------------

    def _send_text(self, address):
        version, text = self.texts[address]
        self._tell('textDocument/didOpen', {
            'textDocument': {'uri': address, 'version': version, 'languageId': 'python', 'text': text}})

    def open(self, name, text):
        """Start to check a text. Returns the address by which the other calls know it."""
        self.number += 1
        address = f'file:///draft/{self.number}/{re.sub("[^A-Za-z0-9._-]", "_", name)}'
        self.texts[address] = 1, text
        self.idle.stop()
        if self.state == 'failed':
            self.failures = []
        if self.state == 'ready':
            self._send_text(address)
        elif not self.pause.isActive():
            self._start()
        return address

    def change(self, address, text):
        """The text is different now. Problems that are found from here on carry the version returned."""
        version, before = self.texts[address]
        if text == before:  # Pyright would not answer.
            return version
        self.texts[address] = version + 1, text
        if self.state == 'ready':
            self._tell('textDocument/didChange', {
                'textDocument': {'uri': address, 'version': version + 1}, 'contentChanges': [{'text': text}]})
        return version + 1

    def close(self, address):
        if self.texts.pop(address, None) and self.state == 'ready':
            self._tell('textDocument/didClose', {'textDocument': {'uri': address}})
        if not self.texts:
            self.idle.start()

    def complete(self, address, line, character, done):
        """What could be written at a place. `done` gets the answer, or None."""
        self._ask('textDocument/completion', {
            'textDocument': {'uri': address}, 'position': {'line': line, 'character': character}}, done)
