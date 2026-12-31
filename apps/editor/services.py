"""What the editors of one window share: a Neovim that is ready in advance, and the language server."""
from PySide6.QtCore import QObject, QTimer

from .colors import Palette
from .language_server import LanguageServer
from .languages import LANGUAGES, read_queries
from .neovim import Neovim, find_problem

SOON, UNUSED = 1500, 5 * 60_000  # Milliseconds: until another one is made ready, and to keep it unused.
WARM = 'python', 'markdown'  # Languages that it is made ready for.


class EditorServices(QObject):
    """Keep one for as long as the window is there. Nothing runs before an editor or `prepare` needs it."""

    def __init__(self, palette=None, libraries=None, parent=None):
        """What Python code that is edited can import is in `libraries`, as {'orchard': its folder}.

        A single file of a package works too, as {'orchard/pick.py': that file}. It is only ever read.
        """
        super().__init__(parent)
        self.palette = palette or Palette()
        self.vim_problem = find_problem()  # Why there are no Vim keys here, or ''.
        self.language_server = LanguageServer(libraries, self)
        self.is_disposed = False
        self.spare = None
        families = {name.partition('.')[0]: True for name in self.palette.syntax}
        self.settings = {'queries': read_queries(), 'colors': families}
        self.soon = QTimer(self, singleShot=True, interval=SOON)
        self.soon.timeout.connect(self.prepare)
        self.unused = QTimer(self, singleShot=True, interval=UNUSED)
        self.unused.timeout.connect(self._drop_spare)

    def _drop_spare(self):
        self.unused.stop()
        if self.spare:
            self.spare.stop()
            self.spare = None

    def _warm_up(self):
        """Neovim reads what it needs for a language when it first sees one, which takes a while."""
        for name in WARM:
            self.spare.run('Editor.prepare(...)', LANGUAGES[name].filetype, LANGUAGES[name].parser)

    def prepare(self):
        """Start a Neovim in advance, so the next editor opens at once. Call it after the first paint."""
        if self.spare or self.vim_problem or self.is_disposed:
            return
        self.spare = spare = Neovim(self.settings)
        spare.program.end_with(self)
        spare.ended.connect(self._drop_spare)
        spare.ready.connect(self._warm_up)
        self.unused.start()

    def take_neovim(self):
        """One for an editor to keep. Another is made ready a little later."""
        self.unused.stop()
        spare, self.spare = self.spare, None
        if spare:
            spare.ended.disconnect(self._drop_spare)
            spare.ready.disconnect(self._warm_up)
        self.soon.start()
        return spare or Neovim(self.settings)

    def dispose(self):
        """End what is still running, without waiting for it."""
        self.is_disposed = True
        self.soon.stop()
        self._drop_spare()
        self.language_server.stop()
