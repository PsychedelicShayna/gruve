"""Exercise the native settings on a disposable profile. Never interact with real sign-ins."""
from importlib.util import find_spec
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

if not find_spec("PySide6"):
    raise unittest.SkipTest("PySide6 is optional")

from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QTextCursor
from PySide6.QtWidgets import QApplication, QLineEdit, QPushButton

from .extras import Keys, More, Overlay, Privacy
from .insertion import bind_insert
from .results import HistoryPage, QueuePage, Unsent, route_summary, step_summary
from .session import Session
from .ui import Page, Shell
from ...core.signin import keys
from ...service.history import Recovery
from ...service.pipeline import Home


class SettingsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, XDG_CONFIG_HOME=str(root)))
        self.home = Home(root / "gruve")
        self.home.ensure()
        self.session = Session(self.home, root, root / "selection.json")
        self.session.data = {"state": "idle", "queue": [], "engine": "segments-assemblyai"}
        self.session.run = self.inline
        self.shell = Shell(self.session)
        self.shell.open(Page)
        self.shell.show()
        self.addCleanup(self.close)

    def close(self):
        self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def inline(self, task, done=None, *, failed=None, finally_=None, **_):
        try:
            result = task()
        except (OSError, ValueError) as error:
            if not failed:
                raise
            failed(str(error))
        else:
            if done:
                done(result)
        finally:
            if finally_:
                finally_()

    def test_long_pipeline_path_keeps_the_leaf_and_back_button_visible(self):
        class Linked(Page):
            title = "Filter Studio   /   " + "clean-up   /   " * 12 + "names.py"

        self.shell.open(Linked)
        self.session.changed.emit({"state": "idle", "queue_start": True})
        self.app.processEvents()
        title = self.shell.title
        self.assertIn("…", title.text())
        self.assertTrue(title.text().endswith("names.py"))
        self.assertEqual(title.toolTip(), Linked.title)
        self.assertEqual(title.accessibleName(), Linked.title)
        self.assertLess(title.geometry().right(), self.shell.status.x())
        self.assertLess(self.shell.back_button.geometry().right(), self.shell.width())
        self.shell.back()
        self.app.processEvents()
        self.assertEqual(title.text(), Page.title)
        self.assertEqual(title.toolTip(), "")

    def test_text_storage_preview_and_recognition_are_three_distinct_choices(self):
        history = self.session.history
        saved = history.start(1, "test", None, "before")
        history.update(saved, "Delivered")
        self.shell.open(Overlay)
        self.shell.current.words.setChecked(True)
        self.shell.current.apply()
        self.assertTrue(history.enabled())
        for keep, hide in ((True, True), (False, True), (False, False), (True, False)):
            self.shell.open(Privacy)
            page = self.shell.current
            page.keep.setChecked(keep)
            page.hide_preview.setChecked(hide)
            page.apply()
            self.assertEqual(history.enabled(), keep)
            self.assertEqual((self.home.root / "hide-last-preview").exists(), hide)
            self.assertTrue((self.home.root / "show-words").exists())
            self.assertEqual(history.text(saved), "before")
        self.shell.open(Overlay)
        self.assertFalse(hasattr(self.shell.current, "hide_preview"))

    def test_busy_retention_change_is_not_presented_as_saved(self):
        self.shell.open(Privacy)
        page = self.shell.current
        page.keep.setChecked(False)
        with patch.object(self.session.history, "configure", side_effect=ValueError("Finish recording")):
            page.apply()
        self.assertIs(self.shell.current, page)
        self.assertIn("Finish recording", self.shell.footer.text())
        self.assertTrue(self.session.history.enabled())

    def test_only_native_masked_entry_writes_a_provider_key(self):
        with patch("gruve.apps.controls.extras.sounds", return_value=False):
            self.shell.open(More)
        more = self.shell.current
        self.assertNotIn("Classic picker", [w.text() for w in more.findChildren(QPushButton)])
        with patch("gruve.apps.controls.extras.detach"):
            more.launch(["xdg-open", str(self.home.root)])
            self.assertIs(more, self.shell.current)
        self.shell.open(Keys)
        page = self.shell.current
        self.assertIsInstance(page, Keys)
        self.assertEqual(page.entry.echoMode(), QLineEdit.Password)
        self.assertEqual(page.provider.currentData(), "anthropic")
        page.entry.setText("synthetic-example")
        page.apply()
        self.assertEqual(page.entry.text(), "")
        self.assertEqual(keys.load_key("anthropic"), "synthetic-example")
        self.assertNotIn("synthetic", self.shell.footer.text())
        page.entry.setText("replacement")
        with patch.object(page, "confirm", return_value=False):
            page.apply()
        self.assertEqual(keys.load_key("anthropic"), "synthetic-example")
        page.entry.setText("edit")
        page.provider.setCurrentIndex(page.provider.findData("openai"))
        self.assertFalse(page.entry.text())
        self.assertFalse(page.save.isEnabled())
        page.entry.setText("malformed test data")
        page.apply()
        self.assertNotIn("malformed", self.shell.footer.text())
        self.assertFalse(page.entry.text())
        self.assertEqual(keys.availability()["openai"], "not set")

    def test_search_uses_a_local_hook_or_returns_to_the_launcher(self):
        self.shell.open(Overlay)
        self.shell.search()
        self.assertEqual(self.shell.stack.count(), 1)
        self.shell.open(Privacy)
        self.shell.current.find = Mock()
        self.shell.search()
        self.shell.current.find.assert_called_once()
        self.assertEqual(self.shell.stack.count(), 2)

    def test_custom_profile_cannot_overwrite_daily_keys(self):
        with patch("gruve.apps.controls.extras.settings_folder", return_value=self.home.root / "other"), \
                patch.object(keys, "availability") as read:
            self.shell.open(Keys)
            self.assertFalse(hasattr(self.shell.current, "entry"))
            read.assert_not_called()

    def test_unsent_records_never_fetch_text_until_copy(self):
        service = Recovery()
        ident = service.add(2, "test", "notes", "original", "processed", incomplete=True)
        self.session.data["unsent"] = service.descriptions()
        self.session.command = Mock(side_effect=lambda request, done, **kwargs: done(service.request(request)))
        self.shell.open(QueuePage)
        self.shell.current.unsent.click()
        page = self.shell.current
        self.assertIsInstance(page, Unsent)
        self.session.command.assert_not_called()
        self.assertIn("missing", page.detail.text())
        with patch("gruve.deliver.desktop.copy_clipboard") as copy:
            page.result.click()
            copy.assert_called_once_with("processed")
            page.raw.click()
            copy.assert_called_with("original")
        self.assertEqual(service.descriptions()[0]["id"], ident)
        with patch.object(page, "confirm", return_value=True):
            page.forget.click()
        page.refresh({"unsent": service.descriptions()})
        self.assertEqual(page.list.count(), 0)
        self.assertFalse(page.result.isEnabled())

    def test_history_distinguishes_a_failed_step_from_delivery(self):
        row = dict(started_preset="old", preset="selected", raw_fallback=True, delivery="ctrl-v",
                   step_info=[dict(name="cleanup", model="example-model")],
                   trace=[dict(name="cleanup", ms=15, outcome="failed", reason="Step failed")])
        self.assertEqual(route_summary(row), "old → selected")
        self.assertIn("original words", step_summary(row))
        self.assertIn("15 ms", step_summary(row))
        self.assertIn("Ctrl + V", step_summary(row))
        self.assertIn("example-model", step_summary(row))
        saved = self.session.history.start(1, "test", "old", "words")
        self.session.history.update(saved, "Delivered", result=row)
        self.shell.open(HistoryPage)
        page = self.shell.current
        self.assertIn("Step failed", page.trace.text())
        self.assertIn("Delivered", page.state.text())
        page.search.setText("cleanup")
        self.assertEqual(page.list.count(), 1)
        page.search.setText("unrelated")
        self.assertEqual(page.list.count(), 0)

    def test_history_run_copies_only_the_new_output_even_when_comparing_changes(self):
        from ...service.test_pipeline import script
        script(self.home.presets / "accent.py", "sys.stdout.write(sys.stdin.read().upper())")
        self.home.select_preset("cleanup-haiku")
        saved = self.session.history.start(1, "test", "notes", "first\nline")
        self.session.history.update(saved, "Not delivered", "saved result",
                                    dict(delivery_issue="focus", trace=[dict(name="notes", outcome="ok")]))
        rows = self.session.history.recent()
        self.shell.open(HistoryPage)
        page = self.shell.current
        self.assertIn("lost focus", page.trace.text())
        page.show_text("Original")
        cursor = page.text.textCursor()
        cursor.setPosition(2)
        cursor.setPosition(8, QTextCursor.KeepAnchor)
        page.text.setTextCursor(cursor)
        page.replay.click()
        trial = self.shell.current
        self.assertEqual(trial.input.toPlainText(), "rst\nli")
        self.assertIn("Anthropic", trial.description.text())
        self.assertTrue(trial.result.document().isEmpty())
        trial.processors.setCurrentIndex(trial.processors.findData("accent.py"))
        self.assertIn("your permissions", trial.warning.text())
        with patch("gruve.deliver.desktop.copy_clipboard") as copy:
            trial.start.click()
            copy.assert_not_called()
            self.assertEqual(trial.output, "RST\nLI")
            trial.diff.click()
            trial.copy_output.click()
            copy.assert_called_once_with("RST\nLI")
        trial.sources_ui["Saved result"].click()
        self.assertEqual(trial.input.toPlainText(), "saved result")
        self.assertFalse(trial.copy_output.isEnabled())
        trial.sources_ui["Original"].click()
        trial.input.setPlainText("scratch")
        trial.start.click()
        self.assertEqual(trial.output, "SCRATCH")
        self.shell.back()
        self.assertIs(self.shell.current, page)
        self.assertEqual(self.session.history.recent(), rows)
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_replay_never_uses_decorated_changes_or_replaced_script(self):
        from ...service.test_pipeline import script
        path = script(self.home.presets / "local", "print('first')")
        self.home.select_preset("local")
        saved = self.session.history.start(1, "test", "notes", "<original>")
        self.session.history.update(saved, "Not delivered", "<final>")
        self.shell.open(HistoryPage)
        page = self.shell.current
        page.show_text("Changes")
        page.text.selectAll()
        page.replay.click()
        trial = self.shell.current
        self.assertEqual(trial.input.toPlainText(), "<original>")
        self.assertNotIn("Selection", trial.sources)
        script(path, "print('second')")
        trial.start.click()
        self.assertIn("changed", trial.status.text())
        self.assertFalse(trial.copy_output.isEnabled())
        trial.reload.click()
        trial.start.click()
        self.assertEqual(trial.output, "second\n")

    def bind(self):
        page = self.shell.current
        editor = QLineEdit()
        editor.read_only = False
        editor.surface = editor
        editor.window_keys = {}
        editor.insert = Mock()
        page.body.addWidget(editor)
        self.identity = "one"
        insert = bind_insert(page, editor, lambda: self.identity)
        self.shell.activateWindow()
        self.app.processEvents()
        self.assertIs(insert, editor.window_keys[Qt.Key_I, Qt.ControlModifier | Qt.ShiftModifier])
        self.session.command = Mock()
        self.session.data["queue"] = [dict(id=8, started=10.0, can_insert=True)]
        return insert, editor

    def test_insert_claim_is_bound_to_document_and_acknowledged_only_on_success(self):
        insert, editor = self.bind()
        insert()
        insert()
        request, received = self.session.command.call_args.args
        self.assertEqual(request, dict(command="insert-here", id=8, started=10.0))
        self.session.command.assert_called_once()
        received(dict(text="test", receipt="insertion"))
        text, done = editor.insert.call_args.args
        self.assertEqual(text, "test")
        self.session.command.assert_called_once()
        done(True)
        self.assertEqual(self.session.command.call_args.args[0],
                         dict(command="discard-unsent", id="insertion"))

    def test_late_result_keeps_its_recovery_copy_instead_of_inserting_elsewhere(self):
        insert, editor = self.bind()
        insert()
        self.identity = "different"
        self.session.command.call_args.args[1](dict(text="private", receipt="insertion"))
        editor.insert.assert_not_called()
        self.session.command.assert_called_once()
        self.assertNotIn("private", self.shell.footer.text())

    def test_no_insertion_from_old_history_when_saving_is_off_or_recording_in_progress(self):
        insert, editor = self.bind()
        history = self.session.history
        ident = history.start(1, "test", None, "old")
        history.update(ident, "Delivered")
        self.session.data["queue"][0]["can_insert"] = False
        insert()
        editor.insert.assert_not_called()
        self.session.data["queue"] = []
        history.set_enabled(self.home, False)
        insert()
        editor.insert.assert_not_called()
        history.set_enabled(self.home, True)
        insert()
        self.assertEqual(editor.insert.call_args.args[0], "old")
