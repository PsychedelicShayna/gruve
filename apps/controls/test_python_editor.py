"""Real asynchronous menu jobs against private presets. No active daemon or editor plugins."""
import os
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, Qt
    from PySide6.QtGui import QTextCursor
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from .gallery import plain
from .language import Language
from .pipelines import Pipelines
from .python_editor import PythonEditor
from .session import Session
from .ui import Page, Shell
from ..filter_studio import nodes
from ...service.pipeline import Home
from ...shape.filters import chain


class EditorTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(root/"config")
        self.home.ensure()
        self.folder = self.home.presets/"notes"
        self.folder.mkdir()
        self.script = self.folder/"10-old.py"
        self.script.write_text('#!/usr/bin/env python3\nraise RuntimeError("no implicit runs")\n')
        self.script.chmod(0o700)
        self.home.select_preset("notes")
        self.enterContext(patch.object(Language, "start"))
        self.enterContext(patch("gruve.apps.controls.syntax.parse", return_value=("Test", {})))
        self.session = Session(self.home, root/"run", root/"state")
        self.session.data = {"engine": "assemblyai", "state": "idle"}
        self.shell = Shell(self.session)
        self.shell.open(Pipelines)
        self.picker = self.shell.current
        self.shell.show()
        self.addCleanup(self.close)
        self.picker.editor()
        self.timeline = self.shell.current
        self.wait(lambda: self.timeline.editable)

    def close(self):
        with patch.object(Page, "confirm", return_value=True):
            self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def wait(self, condition):
        until = time.monotonic()+5
        while not condition():
            self.app.processEvents()
            time.sleep(.005)
            if time.monotonic() > until:
                self.fail(self.shell.footer.text())

    def editor(self):
        self.wait(lambda: isinstance(self.shell.current, PythonEditor) and not self.shell.current.busy)
        return self.shell.current

    def test_create_add_undo_reopen_and_reuse_a_function(self):
        t = self.timeline
        t.add({"type": "trim"})
        t.new.click()
        editor = self.editor()
        editor.name.setText("tidy")
        body = nodes.FUNCTION.replace("return text", "return text.upper()")
        editor.code.selectAll()
        editor.code.insertPlainText(body)
        QTest.keyClick(editor.code, Qt.Key_S, Qt.ControlModifier)
        self.wait(lambda: self.shell.current is t)
        new = self.home.presets/"tidy.py"
        self.assertEqual(nodes.function_body(new.read_text()), body)
        self.assertEqual(self.home.stages(), (self.script,))
        self.assertEqual([item["type"] for item in t.draft.steps], ["file", "trim", "preset"])
        t.undo.click()
        self.assertEqual(t.draft.steps[-1], {"type": "trim"})
        t.redo.click()
        t.commit.click()
        self.wait(lambda: not t.pending)
        self.assertEqual(self.home.stages()[-1], new)
        t.edit.click()
        editor = self.editor()
        self.assertTrue(editor.function)
        self.assertEqual(plain(editor.code), body)
        self.assertFalse(editor.dirty)
        editor.add_step.click()
        self.assertEqual(t.draft.steps[-1], t.draft.steps[-2])

    def test_legacy_file_refuses_accidental_update_or_conflicting_save(self):
        self.shell.back()
        self.picker.script.click()
        editor = self.editor()
        self.assertEqual(plain(editor.code), self.script.read_text())
        self.assertFalse(editor.function)
        editor.code.moveCursor(QTextCursor.End)
        editor.code.insertPlainText("# edit\n")
        self.assertTrue(editor.dirty)
        with patch.object(editor, "confirm", return_value=False):
            editor.choose(0)
            self.assertIsNotNone(editor.stage)
            editor.save_script.click()
            self.shell.back()
        self.assertIs(editor, self.shell.current)
        self.assertNotIn("# edit", self.script.read_text())
        self.session.data["queue"] = [{"id": 3}]
        self.session.changed.emit(self.session.data)
        self.assertFalse(editor.save_script.isEnabled())
        self.session.data["queue"] = []
        self.session.changed.emit(self.session.data)
        self.script.write_text(nodes.STARTER)
        with patch.object(editor, "confirm", return_value=True):
            editor.save_script.click()
            self.wait(lambda: not editor.busy)
        self.assertIn("Clone", self.shell.footer.text())
        self.assertTrue(editor.dirty)
        editor.clone.click()
        self.assertIn("companion", editor.detail.text())
        editor.save_only.click()
        self.wait(lambda: self.shell.current is editor.timeline)
        self.assertEqual(self.script.read_text(), nodes.STARTER)
        self.assertTrue((self.home.presets/"10-old-copy.py").read_text().endswith("# edit\n"))
        self.assertEqual(self.home.stages(), (self.script,))
        self.assertFalse(editor.timeline.compare.isHidden())

    def test_literal_separators_are_never_silently_rewritten(self):
        original = '#!/usr/bin/env python3\nvalue = """x\u2028y\u2029🪐\u00a0z"""\n# x\u2028print("comment")\n'
        self.script.write_text(original)
        self.timeline.reset()
        self.wait(lambda: self.timeline.editable)
        self.timeline.edit.click()
        editor = self.editor()
        self.assertTrue(editor.lossy)
        self.assertEqual(editor.source(), original)
        editor.code.moveCursor(QTextCursor.End)
        editor.code.insertPlainText("# edit\n")
        with patch.object(editor, "confirm", return_value=False) as prompt:
            editor.save_script.click()
            prompt.assert_called_once()
        self.assertEqual(self.script.read_text(), original)
        self.assertTrue(editor.dirty)

    def test_failed_save_does_not_discard_source_or_write_a_partial_file(self):
        self.timeline.new.click()
        editor = self.editor()
        editor.name.setText("mistake.py")
        editor.code.selectAll()
        editor.code.insertPlainText("def broken(")
        editor.save_script.click()
        self.assertTrue(editor.dirty)
        self.assertEqual(plain(editor.code), "def broken(")
        self.assertFalse((self.home.presets/"mistake.py").exists())
        editor.code.selectAll()
        editor.code.insertPlainText(nodes.FUNCTION)
        editor.name.setText("../invalid.py")
        editor.save_script.click()
        self.wait(lambda: not editor.busy)
        self.assertIn("filename", self.shell.footer.text())
        self.assertTrue(editor.inner.isEnabled())
        self.assertFalse((self.home.root/"invalid.py").exists())

    def test_confirmed_save_waiting_on_a_lock_is_invalidated_by_recording_or_disconnect(self):
        self.timeline.edit.click()
        editor = self.editor()
        original = self.script.read_text()
        editor.code.moveCursor(QTextCursor.End)
        editor.code.insertPlainText("# pending\n")
        for status in ({"queue": [{"id": 1}], "state": "transcribing"}, {}):
            with chain.lock(self.home), patch.object(editor, "confirm", return_value=True):
                editor.save_script.click()
                self.assertTrue(editor.saving)
                self.session.data = status
                self.session.changed.emit(status)
                self.assertTrue(editor.invalidation.is_set())
                self.session.data = {"state": "idle"}
                self.session.changed.emit(self.session.data)
            self.wait(lambda: not editor.busy)
            self.assertTrue(editor.dirty)
            self.assertEqual(self.script.read_text(), original)
        self.session.data = {}
        self.session.changed.emit({})
        self.assertFalse(editor.save_script.isEnabled())
        self.assertTrue(editor.clone.isEnabled())

    def test_recovery_copy_survives_a_broken_parent_and_never_overwrites(self):
        self.timeline.edit.click()
        editor = self.editor()
        editor.code.moveCursor(QTextCursor.End)
        editor.code.insertPlainText("# keep me\n")
        editor.clone.click()
        chain.manifest(self.folder).write_text("invalid")
        target = self.home.presets/"10-old-copy.py"
        target.write_text("occupied")
        editor.save_script.click()
        self.wait(lambda: not editor.busy)
        self.assertEqual(target.read_text(), "occupied")
        self.folder.rename(self.home.presets/"renamed")
        editor.name.setText("recovered")
        editor.save_script.click()
        self.wait(lambda: self.shell.current is self.timeline)
        self.assertTrue((self.home.presets/"recovered.py").read_text().endswith("# keep me\n"))
        self.assertFalse(self.timeline.compare.isHidden())
        self.assertFalse(self.timeline.draft.dirty)

    def test_loading_a_new_chain_and_discarding_the_parent_never_applies_the_child(self):
        self.timeline.add({"type": "upper"})
        self.timeline.new.click()
        editor = self.editor()
        editor.name.setText("late")
        chain.save(self.home, "notes", self.timeline.draft.doc["revision"], [{"type": "lower"}])
        editor.save_script.click()
        self.wait(lambda: self.shell.current is self.timeline)
        self.assertEqual(self.timeline.draft.steps[-1], {"type": "upper"})
        self.assertTrue((self.home.presets/"late.py").exists())
        self.assertEqual(self.home.stages()[0].name, "lower")
        self.assertFalse(self.timeline.compare.isHidden())

    def test_sample_is_opt_in_and_stale_results_cannot_reappear(self):
        entered, release = threading.Event(), threading.Event()

        def hold(source, sample, cancelled):
            entered.set()
            release.wait(3)
            self.assertTrue(cancelled.is_set())
            return {"output": "old", "stderr": "", "exit": 0}

        with patch.object(nodes, "preview", side_effect=hold) as runner:
            self.timeline.edit.click()
            editor = self.editor()
            runner.assert_not_called()
            editor.sample.button.click()
            self.wait(entered.is_set)
            editor.sample.input.setPlainText("changed")
            release.set()
            self.wait(lambda: not editor.sample.running)
            self.assertEqual(editor.sample.output.toPlainText(), "")
            self.assertEqual(editor.sample.status.text(), "Stopped")
            runner.assert_called_once()

    def test_saving_blocks_close_until_revision_is_installed(self):
        original = nodes.request
        release = threading.Event()
        self.timeline.new.click()
        editor = self.editor()
        editor.name.setText("slow.py")

        def slow(*args, **kwargs):
            release.wait(3)
            return original(*args, **kwargs)

        with patch.object(nodes, "request", side_effect=slow):
            editor.save_only.click()
            self.assertTrue(editor.saving)
            self.shell.back()
            self.assertIs(self.shell.current, editor)
            release.set()
            self.wait(lambda: self.shell.current is self.timeline)
        self.assertTrue(editor.departed)
        self.assertTrue(editor.language.stopped)
        self.assertFalse(self.timeline.draft.dirty)
        self.assertIn({"type": "preset", "name": "slow.py"}, list(nodes.scripts(self.timeline.draft.doc)))

    def test_recognized_model_is_shown_as_skipped_instead_of_repeating_input(self):
        self.timeline.new.click()
        editor = self.editor()
        with patch.object(nodes, "preview", return_value={"skipped": True, "exit": 0,
                                                         "output": "echo", "stderr": "Requires OpenAI"}):
            editor.sample.run()
            self.wait(lambda: editor.sample.running is None)
        self.assertEqual(editor.sample.status.text(), "Skipped offline")
        self.assertEqual(editor.sample.output.toPlainText(), "Requires OpenAI")

    def test_invalid_or_empty_function_and_close_during_sample(self):
        self.timeline.new.click()
        editor = self.editor()
        editor.code.selectAll()
        editor.code.insertPlainText("def transform(text):\n    return ' '")
        with patch.object(nodes, "preview", return_value={"exit": 0, "output": " ", "stderr": ""}):
            editor.sample.run()
            self.wait(lambda: editor.sample.running is None)
        self.assertIn("raw words", editor.sample.status.text())
        entered = threading.Event()

        def slow(source, text, stop):
            entered.set()
            stop.wait(3)
            return {"output": "", "stderr": "", "exit": 1}

        with patch.object(nodes, "preview", side_effect=slow), patch.object(Page, "confirm", return_value=True):
            editor.sample.run()
            self.wait(entered.is_set)
            self.shell.close()
            self.assertTrue(editor.sample.finished.is_set())
