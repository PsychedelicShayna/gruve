"""Ask a real menu window for a page over its socket, without a display."""
import os
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from . import home
from .deep_links import serve_pages
from ...core.menu_window import RELEASE
from .devices import REGULAR, TRIAL
from .graph_studio import Studio
from .session import Session
from .ui import Shell
from ...post import studio
from ...service import native
from ...service.pipeline import Home


class Pages(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(self.root / "config")
        self.home.ensure()
        self.enterContext(patch.object(home, "assistant_state", return_value={REGULAR: "On", TRIAL: "Off"}))
        self.enterContext(patch.object(home, "current_voice", return_value="Fable"))
        self.enterContext(patch.object(home, "phone_status", return_value="Unavailable"))
        self.shell = Shell(Session(self.home, self.root, self.root / "state"))
        self.shell.open(home.Menu)
        self.addCleanup(self.close)
        self.server = serve_pages(self.shell, self.root)
        self.addCleanup(self.server.close)

    def close(self):
        self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def ask(self, page, profile=None):
        """The caller is another process in real life, so it must not block this event loop."""
        answers = []

        def call():
            try:
                answers.append(native.open_page(self.root, (str(os.getpid()), "1"), page, profile))
            except (OSError, RuntimeError, ValueError) as error:
                answers.append(error)
        thread = threading.Thread(target=call)
        thread.start()
        until = time.monotonic() + 10
        while thread.is_alive() and time.monotonic() < until:
            self.app.processEvents()
        thread.join(1)
        return answers[0]

    def test_a_named_profile_opens_and_a_second_one_replaces_it(self):
        for name in ("First", "Second"):
            studio.make_processor(self.home, name)
        self.assertEqual(self.ask("studio", "First"), dict(menu="opened", page="studio", profile="First"))
        page = self.shell.current
        self.assertIsInstance(page, Studio)
        self.assertEqual(page.doc.owner, "First")
        studio.make_processor(self.home, "Third")  # Written by voice while Studio is open.
        self.assertEqual(self.ask("studio", "Third")["profile"], "Third")
        self.assertIs(self.shell.current, page)
        self.assertEqual(page.doc.owner, "Third")

    def test_a_page_without_a_profile_stays_as_it_was(self):
        self.assertEqual(self.ask("keys")["page"], "keys")
        self.assertIn("Only Studio", str(self.ask("keys", "First")))

    def replace(self, release):
        answers = []
        thread = threading.Thread(target=lambda: answers.append(
            native.make_way(self.root, (str(os.getpid()), "1"), release)))
        thread.start()
        until = time.monotonic() + 10
        while thread.is_alive() and time.monotonic() < until:
            self.app.processEvents()
        thread.join(1)
        self.app.processEvents()
        return answers[0]

    def test_the_shortcut_of_the_same_release_keeps_the_window(self):
        self.shell.show()
        self.assertFalse(self.replace(RELEASE))
        self.assertTrue(self.shell.isVisible())

    def test_the_shortcut_of_another_release_closes_the_window(self):
        self.shell.show()
        self.assertTrue(self.replace("/somewhere/else"))
        self.assertFalse(self.shell.isVisible())

    def test_unsaved_edits_keep_a_window_that_another_release_asked_to_close(self):
        self.shell.show()
        with patch.object(self.shell.current, "can_leave", return_value=False):
            self.assertTrue(self.replace("/somewhere/else"))
            self.assertTrue(self.shell.isVisible())

    def test_a_window_from_before_this_question_stays(self):
        with patch("gruve.apps.controls.deep_links.make_way", side_effect=KeyError("page")):
            self.assertFalse(self.replace("/somewhere/else"))

    def test_an_older_window_that_ignores_the_name_is_reported(self):
        studio.make_processor(self.home, "First")
        with patch("gruve.apps.controls.deep_links.json.dumps", return_value='{"menu": "opened", "page": "studio"}'):
            self.assertIn("did not show First", str(self.ask("studio", "First")))


if __name__ == "__main__":
    unittest.main()
