"""One Neovim in its sandbox, spoken to over msgpack-RPC without ever waiting for it."""
from pathlib import Path

from PySide6.QtCore import QObject, Signal

from .processes import Program
from .sandbox import BUBBLEWRAP, MEMORY, NEOVIM, enclose, find_missing

try:
    import msgpack
except ImportError:
    msgpack = None

ENGINE = Path(__file__).with_name('engine.lua')
# What it says around the text comes as separate messages, instead of being drawn.
APART = {'rgb': True, 'ext_linegrid': True, 'ext_cmdline': True, 'ext_messages': True, 'ext_popupmenu': True}


def find_problem():
    """Why Vim keys cannot work on this computer, or an empty string."""
    names = {BUBBLEWRAP.name: 'Bubblewrap', NEOVIM.name: 'Neovim'}
    missing = [names[name] for name in find_missing(NEOVIM, BUBBLEWRAP)] + ['python-msgpack'] * (msgpack is None)
    return f'Vim keys need {" and ".join(missing)}.' if missing else ''


class Neovim(QObject):
    ready = Signal()
    told = Signal(str, object)  # A message from engine.lua, or 'redraw' from Neovim itself.
    ended = Signal(str)         # Without being told to, and why if that is known.
    # Its own drawing of the text is ignored. It is as wide as possible, because each row that Neovim
    # breaks off itself could move the columns after it by one.
    SCREEN = 10_000, 5

    def __init__(self, settings):
        super().__init__()
        self.settings = settings
        self.answer = None      # Called with the name and arguments of a question that Neovim waits on.
        self.is_ready = False
        self.reason = ''
        self.complaints = []    # Requests that failed. There should be none.
        self.number, self.waiting = 0, {}
        self.unpacker = msgpack.Unpacker(raw=False, strict_map_key=False, unicode_errors='surrogateescape')
        self.program = Program(enclose(
            NEOVIM, '--embed', '--clean', '-n', '-i', 'NONE', '--noplugin', '--cmd', 'syntax off', memory=MEMORY))
        self.program.heard.connect(self._hear)
        self.program.gone.connect(self._leave)
        self.request('nvim_ui_attach', *self.SCREEN, APART)
        self.request('nvim_get_chan_info', 0, done=self._load)

    def _load(self, channel):
        def loaded(done):
            if done:
                self.is_ready = True
                self.ready.emit()
            else:
                self.reason = 'Vim keys need Neovim 0.11 or later.'
                self.stop()
                self.ended.emit(self.reason)

        if channel:
            self.run(ENGINE.read_text(), channel['id'], self.settings, done=loaded)

    def _leave(self):
        self.ended.emit(self.reason)

    def _send(self, *message):
        self.program.say(msgpack.packb(message))

    def _hear(self, data):
        self.unpacker.feed(data)
        for kind, *message in self.unpacker:
            if kind == 1:
                number, error, value = message
                if error:
                    self.complaints.append(str(error))
                if done := self.waiting.pop(number, None):
                    done(None if error else value)
            elif kind == 2:
                self.told.emit(*message)
            else:
                self._reply(*message)

    def _reply(self, number, name, arguments):
        # Neovim stands still until this is answered, whatever happens here.
        error = value = None
        try:
            value = self.answer(name, arguments) if self.answer else None
        except Exception as problem:
            error = repr(problem)
            raise
        finally:
            self._send(1, number, error, value)

    def request(self, method, *arguments, done=None):
        """Ask for something. `done` gets the answer, or None if it failed."""
        self.number += 1
        if done:
            self.waiting[self.number] = done
        self._send(0, self.number, method, arguments)

    def run(self, code, *arguments, done=None):
        self.request('nvim_exec_lua', code, arguments, done=done)

    def type(self, keys):
        self._send(2, 'nvim_input', [keys])

    def stop(self):
        self.answer = None
        self.waiting.clear()
        self.program.end()
