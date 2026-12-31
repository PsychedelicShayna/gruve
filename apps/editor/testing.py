"""What the tests of the editor share: one application without a screen, and editors that end with their test."""
import os
from pathlib import Path
import sys
import traceback
import unittest
from unittest.mock import patch

try:
    from PySide6.QtWidgets import QApplication
except ModuleNotFoundError as exc:
    if exc.name != 'PySide6':
        raise
    raise unittest.SkipTest('PySide6 is optional') from None

from . import language_server
from .drive import Driver, wait
from .language_server import LanguageServer
from .neovim import find_problem
from .processes import running
from .sandbox import BUBBLEWRAP, find_missing
from .services import EditorServices


class QtCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM='offscreen'):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def run(self, result=None):
        """An error in what Qt calls is only printed otherwise, and the test would pass."""
        troubles = []
        self.addCleanup(lambda: self.assertEqual(troubles, []))
        with patch.object(sys, 'excepthook', lambda kind, error, trace: troubles.append(
                ''.join(traceback.format_exception(error)))):
            return super().run(result)


class EditorCase(QtCase):
    """Without the language server, unless a test asks for it."""

    def setUp(self):
        self.services = EditorServices()
        self.services.language_server.state = 'missing'
        self.addCleanup(self._end)

    def _end(self):
        self.services.dispose()
        wait(lambda: not running, what='the end of all programs')

    def start(self, text='', language='python', **options):
        driver = Driver(text, language, services=self.services, **options)
        self.addCleanup(driver.close)
        return driver


class VimCase(EditorCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        if problem := find_problem():
            raise unittest.SkipTest(problem)


class ServedCase(EditorCase):
    """With a language server that does what the texts tell it to."""

    def setUp(self):
        stand_in = [sys.executable, '-I', str(Path(__file__).with_name('stand_in.py'))]
        replacement = patch.object(language_server, 'enclose', lambda *_, **__: stand_in)
        replacement.start()
        self.addCleanup(replacement.stop)
        super().setUp()
        self.server = self.services.language_server
        self.server.state = 'stopped'
        self.server.pause.setInterval(1)


def needs_pyright(test):
    return unittest.skipIf(LanguageServer().state == 'missing', 'Pyright is optional')(test)


def needs_sandbox(test):
    return unittest.skipIf(find_missing(BUBBLEWRAP), 'Bubblewrap is optional')(test)
