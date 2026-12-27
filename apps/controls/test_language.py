import os
import unittest
from unittest.mock import patch

try:
    from PySide6.QtWidgets import QApplication
    from PySide6.QtGui import QTextCursor
except ImportError:
    raise unittest.SkipTest("Qt is optional")

from .code_edit import PythonText
from .language import Language, Messages, frame, suggestions, URI


class FramingTests(unittest.TestCase):
    def test_multiple_and_fragmented_unicode_messages(self):
        wire = frame({"method": "one", "params": "mañana 🪐"}) + frame({"id": 2})
        for cut in range(len(wire)):
            channel = Messages()
            result = [*channel.feed(wire[:cut]), *channel.feed(wire[cut:])]
            self.assertEqual(result[0]["params"], "mañana 🪐")
            self.assertEqual(result[1]["id"], 2)
        for bad in (b"Content-Length: -1\r\n\r\n", b"x"*4097, b"Content-Length: 9200000\r\n\r\n"):
            with self.assertRaises(ValueError):
                list(Messages().feed(bad))

    def test_offers_only_identifiers_with_no_imports_or_commands(self):
        reply = [{"label": "isupper"}, {"label": "upper"}, {"label": "do()"},
                 {"label": "foo", "additionalTextEdits": [{}]}, {"label": "foo", "command": "install"}]
        self.assertEqual(suggestions({"items": reply}, "upp"), ["upper", "isupper"])


class LanguageTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])

    def setUp(self):
        self.code = PythonText()
        self.addCleanup(self.code.deleteLater)
        self.lsp = Language(self.code)
        self.addCleanup(self.lsp.stop)
        self.send = self.enterContext(patch.object(self.lsp, "send"))
        self.code.setPlainText("value = '🪐' + x\ntext.upp")
        self.lsp.receive({"id": 1, "result": {}})

    def test_older_diagnostics_never_mark_or_select_new_text(self):
        self.assertEqual(self.send.call_args.args[0], "textDocument/didOpen")
        region = {"start": {"line": 0, "character": 15}, "end": {"line": 0, "character": 16}}
        msg = {"method": "textDocument/publishDiagnostics",
               "params": {"version": 1, "uri": URI, "diagnostics": [{"range": region, "message": "unknown"}]}}
        self.lsp.receive(msg)
        self.lsp.jump()
        self.assertEqual(self.code.textCursor().selectedText(), "x")
        self.code.insertPlainText("y")
        self.lsp.receive(msg)
        self.assertFalse(self.lsp.problems)
        self.lsp.send_text()
        self.assertEqual(self.send.call_args.args[0], "textDocument/didChange")
        self.lsp.receive(msg)
        self.assertFalse(self.lsp.problems)

    def test_completion_rechecks_revision_cursor_and_draft(self):
        self.code.moveCursor(QTextCursor.End)
        self.lsp.complete()
        _, version, pos = self.lsp.pending
        self.code.moveCursor(QTextCursor.Start)
        self.lsp.insert(version, pos, "upp", "upper")
        self.assertTrue(self.code.toPlainText().endswith("upp"))
        self.code.moveCursor(QTextCursor.End)
        self.lsp.insert(version, pos, "upp", "upper")
        self.assertTrue(self.code.toPlainText().endswith("upper"))
        self.assertIsNone(self.lsp.pending)
        self.code.moveCursor(QTextCursor.Left)
        self.code.moveCursor(QTextCursor.Left)
        self.lsp.insert(version, pos, "upp", "changed")
        self.assertTrue(self.code.toPlainText().endswith("upper"))

    def test_undo_inside_debounce_restores_diagnostics_without_sending_identical_text(self):
        region = {"start": {"line": 1, "character": 5}, "end": {"line": 1, "character": 8}}
        self.code.insertPlainText("a")
        self.lsp.receive({"method": "textDocument/publishDiagnostics",
                          "params": {"version": 1, "uri": URI,
                                     "diagnostics": [{"range": region, "message": "no such attribute"}]}})
        self.assertFalse(self.lsp.problems)
        self.code.undo()
        self.lsp.send_text()
        self.assertEqual(self.lsp.version, 1)
        self.assertIn("no such attribute", self.lsp.problems[0][1])
        self.assertEqual(self.send.call_count, 2)  # initialized and didOpen.

    def test_unavailable_language_server_leaves_editor_usable(self):
        with patch("gruve.apps.controls.language.Path.is_file", return_value=False):
            self.lsp.start()
        self.assertTrue(self.lsp.stopped)
        self.assertFalse(self.code.isReadOnly())
