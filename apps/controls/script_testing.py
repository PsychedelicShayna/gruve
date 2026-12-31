"""What the tests of the script page share: a made-up library, and the page on top of a stand-in timeline."""
import os
from tempfile import TemporaryDirectory
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QRect
    from PySide6.QtGui import QKeyEvent
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest('PySide6 is optional') from None

from .arrange import Draft
from .model_list import Lister
from .python_editor import PythonEditor
from .session import Session
from .test_script_files import build_library
from .ui import Page, Shell
from ..editor.drive import find_keys
from ..editor.language_server import LanguageServer
from ..editor.processes import running
from ...post.catalog_fixture import listed
from ...shape.filters import gallery


class Steps(Page):
    """What the script page needs from a timeline, with a real draft. It is told about every save."""

    def __init__(self, shell, name):
        super().__init__(shell)
        self.name, self.told = name, []
        self.draft = Draft(gallery.document(self.home, name))

    def script_saved(self, draft, result, add):
        self.told.append((result['stage'], result['changed'], add))
        if not result['changed']:
            draft.doc = result['doc']
            if add:
                self.accept(draft, result['stage'])

    def accept(self, draft, stage):
        draft.add(stage)

    def replace(self, draft, index, stage):
        draft.replace(index, stage)


class ScriptPageCase(unittest.TestCase):
    checks = False  # Whether Pyright runs. It takes seconds to start.

    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM='offscreen'):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        self.home = build_library(self.enterContext(TemporaryDirectory()))
        self.presets = self.home.presets
        self.lists = listed(self)  # A saved model list, so that no test reads one from disk or asks a provider.
        self.asked = self.enterContext(patch.object(Lister, 'ask', return_value=False))
        if not self.checks:
            self.enterContext(patch.object(LanguageServer, '_start'))
        self.session = Session(self.home, self.home.root / 'run', self.home.root / 'state')
        self.session.data = {'engine': 'assemblyai', 'state': 'idle', 'queue': []}
        self.shell = Shell(self.session)
        self.shell.show()
        self.addCleanup(self.close)
        self.confirmed = self.enterContext(patch.object(Page, 'confirm', return_value=True))

    def close(self):
        with patch.object(Page, 'confirm', return_value=True):
            self.wait(lambda: not getattr(self.shell.current, 'saving', False))
            self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)
        self.wait(lambda: not running)

    def wait(self, is_done, seconds=5):
        until = time.monotonic() + seconds
        while not is_done():
            self.app.processEvents()
            time.sleep(.002)
            if time.monotonic() > until:
                self.fail(self.shell.footer.text())

    def open(self, name='notes', step=None, **options):
        self.shell.open(Steps, name)
        self.steps = self.shell.current
        return self.open_page(self.steps, step, **options)

    def open_page(self, *arguments, **options):
        self.shell.open(PythonEditor, *arguments, **options)
        return self.use_page()

    def use_page(self):
        self.page = page = self.shell.current
        self.assertIsInstance(page, PythonEditor, self.shell.footer.text())
        self.wait(lambda: not page.busy and page.current)
        self.settle()
        return page

    def settle(self):
        code = self.page.code
        self.wait(lambda: code.is_disposed or (code.session.is_settled or not code.session.neovim)
                  and not code.refresh.isActive())

    def type(self, text):
        """Press keys, named as in Vim's help."""
        for code, held, char in find_keys(text):
            for kind in (QEvent.ShortcutOverride, QEvent.KeyPress, QEvent.KeyRelease):
                QApplication.sendEvent(self.page.code.surface, QKeyEvent(kind, code, held, char))
        self.settle()

    def write(self, text):
        """Another text in the editor, as if someone had typed it."""
        self.page.code.replace_all(text)  # The file keeps its final newline, or the lack of one.
        self.wait(lambda: self.page.code.text().rstrip('\n') == text.rstrip('\n'))
        self.settle()

    def choose(self, *key):
        self.page.choose(self.page.survey.find(key))
        self.wait(lambda: self.page.current.file.key == key and not self.page.busy)
        self.settle()

    def saved(self):
        self.wait(lambda: not self.page.saving and not self.page.waiting)

    def check_sight(self, *widgets):
        """All of these are completely visible, on a big screen, a small one and one that is enlarged to 200 %."""
        page = self.shell.current
        for width, height in ((1540, 1030), (900, 620), (960, 540)):
            self.shell.screen_area = QRect(0, 0, width, height)
            self.shell.fit(page)
            for _ in range(3):
                self.app.processEvents()
            for widget in widgets:
                with self.subTest(screen=(width, height), widget=widget.text()):
                    self.assertEqual(widget.visibleRegion().boundingRect(), widget.rect())
