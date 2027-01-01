"""Qt is optional. Exercise the real pages without a display, microphone or user services."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

try:
    from PySide6.QtWidgets import (
        QApplication, QComboBox, QFrame, QLabel, QLineEdit, QListWidget, QPlainTextEdit, QPushButton, QSlider,
    )
    from PySide6.QtCore import QEvent, QPoint, Qt
    from PySide6.QtGui import QWindow
    from PySide6.QtTest import QTest
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from . import conversations, home
from .devices import Assistant, REGULAR, TRIAL
from .extras import Overlay, Privacy
from .launcher_stand_in import Recorder
from .graph_studio import Studio
from .pipelines import Pipelines
from .recognize import Recognize, MODES
from .results import HistoryPage, QueuePage, changes
from .session import Session
from .theme import panel
from .ui import Page, Shell
from .voices import Voices
from ...core.engines import AFTER_STOP, SEGMENTED, STREAMING, RECOGNITION
from ...core.segmentation import Segmentation
from ...service.pipeline import Home


def drag(shell, start, by=QPoint(60, 40)):
    """Press, move and release as the window system would report it. `start` is a widget or a point in the window.
    Say how far the window moved."""
    window, before = shell.windowHandle(), shell.pos()
    if not isinstance(start, QPoint):
        start = start.mapTo(shell, start.visibleRegion().boundingRect().center())
    start += before
    QTest.mousePress(window, Qt.LeftButton, Qt.NoModifier, start - shell.pos())
    for step in range(1, 5):
        QTest.mouseMove(window, start + by * step / 4 - shell.pos())
    QTest.mouseRelease(window, Qt.LeftButton, Qt.NoModifier, start + by - shell.pos())
    return shell.pos() - before


class Plain(Page):
    """A page that knows nothing about dragging."""

    def __init__(self, shell):
        super().__init__(shell)
        self.card = panel(self.body, margin=30)
        self.words, self.selectable = QLabel("Words"), QLabel("Words to select")
        self.selectable.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.off, self.still = QPushButton("Off"), QSlider(Qt.Horizontal)
        self.off.setEnabled(False)
        self.still.setRange(0, 0)
        self.used = [self.selectable, self.off, self.still, QPushButton("On"), QSlider(Qt.Horizontal), QComboBox(),
                     QLineEdit("Text"), QPlainTextEdit("Text"), QListWidget()]
        for widget in (self.words, *self.used):
            self.card.addWidget(widget)


class MenuTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        tmp = self.enterContext(tempfile.TemporaryDirectory())
        self.root = Path(tmp)
        self.home = Home(self.root/"config")
        self.home.ensure()
        self.session = s = Session(self.home, self.root, self.root/"state")
        s.data = {"state": "idle", "engine": "segments-soniox", "queue": []}
        # Run the local UI tasks synchronously, with all external services replaced.
        s.run = self.inline
        self.sent = []
        s.command = self.command
        self.enterContext(patch.object(home, "assistant_state", return_value={REGULAR:"On", TRIAL:"Off"}))
        self.enterContext(patch.object(home, "current_voice", return_value="Fable"))
        self.enterContext(patch.object(home, "phone_status", return_value="Unavailable"))
        self.shell = Shell(s)
        self.shell.open(home.Menu)
        self.shell.show()
        self.menu = self.shell.current
        self.addCleanup(self.close)

    def close(self):
        self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def inline(self, task, done=None, *, finally_=None, failed=None, **kwargs):
        try:
            value = task()
        except (OSError, RuntimeError, ValueError) as error:
            (failed or self.shell.warn)(str(error))
        else:
            if done:
                done(value)
        finally:
            if finally_:
                finally_()

    def command(self, message, done=None, **kwargs):
        if message["command"] == "engines":
            done(dict(engine="segments-soniox", engines=[*RECOGNITION, "third-party"]))
        else:
            self.sent.append(message)

    def test_search_enter_back_and_offline(self):
        self.assertTrue(self.menu.clip.parentWidget().isHidden())
        self.menu.search.setText("vad")
        self.assertEqual(self.menu.matches(), [self.menu.rows["Mode"]])
        QTest.keyClick(self.menu.search, Qt.Key_Return)
        self.assertIsInstance(self.shell.current, Recognize)
        self.session.data = {}
        self.session.changed.emit({})
        self.assertFalse(self.shell.current.use.isEnabled())
        QTest.keyClick(self.shell, Qt.Key_Escape)
        self.assertEqual(self.shell.current, self.menu)
        self.assertEqual(self.menu.rows["Provider"].value.text(), "Offline")
        self.assertFalse(self.sent)

    def test_the_window_can_be_dragged_by_what_does_nothing_else(self):
        self.shell.open(Plain)
        page = self.shell.current
        by = QPoint(60, 40)
        self.app.processEvents()
        frame = page.words.parentWidget()
        self.assertIsInstance(frame, QFrame)
        for start in (self.shell.title, self.shell.orb, self.shell.status, self.shell.footer, page.words,
                      QPoint(5, 300), frame.mapTo(self.shell, QPoint(8, 8))):
            with self.subTest(start=start):
                self.assertEqual(drag(self.shell, start), by)
        for widget in (*page.used, self.shell.back_button):
            with self.subTest(widget=widget):
                self.assertEqual(drag(self.shell, widget), QPoint())
        first = page.selectable.mapTo(self.shell, QPoint(1, page.selectable.height() // 2))
        self.assertEqual(drag(self.shell, first), QPoint())
        self.assertTrue(page.selectable.selectedText())

    def test_a_click_or_another_button_does_not_move_the_window(self):
        near = QPoint(QApplication.startDragDistance() - 1, 0)
        self.assertEqual(drag(self.shell, self.shell.title, near), QPoint())
        with patch.object(QWindow, "startSystemMove") as handed:
            window, at = self.shell.windowHandle(), self.shell.orb.geometry().center() + QPoint(23, 16)
            QTest.mousePress(window, Qt.RightButton, Qt.NoModifier, at)
            QTest.mouseMove(window, at + QPoint(50, 50))
            QTest.mouseRelease(window, Qt.RightButton, Qt.NoModifier, at + QPoint(50, 50))
        handed.assert_not_called()

    def test_the_window_manager_moves_the_window_when_it_can(self):
        with patch.object(QWindow, "startSystemMove", return_value=True) as handed:
            self.assertEqual(drag(self.shell, self.shell.title), QPoint())
        handed.assert_called_once_with()

    def test_a_page_opens_where_the_window_was_dragged_and_stays_on_the_screen(self):
        area = self.shell.screen_area = QApplication.primaryScreen().availableGeometry()
        by = QPoint(60, 40)
        self.shell.open(Plain)
        self.shell.current.width_hint, self.shell.current.height_hint = 400, 500
        self.shell.fit(self.shell.current)
        middle = self.shell.geometry().center()
        self.assertLessEqual((middle - area.center()).manhattanLength(), 2)
        self.assertEqual(drag(self.shell, self.shell.title, by), by)
        with patch.multiple(Plain, width_hint=300, height_hint=400):
            self.shell.open(Plain)
            self.assertLessEqual((self.shell.geometry().center() - middle - by).manhattanLength(), 2)
            self.shell.back()
            self.assertLessEqual((self.shell.geometry().center() - middle - by).manhattanLength(), 2)
            drag(self.shell, self.shell.title, QPoint(area.width() // 2, area.height() // 2))
            self.assertFalse(area.contains(self.shell.geometry()))
            self.shell.open(Plain)
            self.assertTrue(area.contains(self.shell.geometry()))

    def test_the_header_shows_that_it_can_be_dragged(self):
        for part in (self.shell.title, self.shell.orb, self.shell.status):
            self.assertEqual(part.cursor().shape(), Qt.OpenHandCursor)
        self.assertEqual(self.shell.back_button.cursor().shape(), Qt.PointingHandCursor)
        self.assertEqual(self.menu.search.cursor().shape(), Qt.IBeamCursor)

    def test_every_advertised_engine_can_be_selected(self):
        self.shell.open(Recognize)
        page = self.shell.current
        seen = set()
        for i in range(page.provider.count()):
            page.provider.setCurrentIndex(i)
            for mode in (None, *MODES):
                if mode:
                    if not page.segments[mode].isEnabled():
                        continue
                    page.segments[mode].click()
                for j in range(page.model.count()):
                    page.model.setCurrentIndex(j)
                    engine = page.model.currentData()
                    seen.add(engine)
                    if page.key:
                        self.assertEqual(page.key, (RECOGNITION[engine].provider, RECOGNITION[engine].mode))
                        self.assertEqual(page.gates.parentWidget().isHidden(), page.mode == STREAMING)
                    self.assertTrue(page.use.isEnabled())
        self.assertEqual(seen, {*RECOGNITION, "third-party"})
        self.assertFalse(self.sent)

    def test_unsaved_settings_follow_provider_and_mode(self):
        self.shell.open(Recognize)
        page = self.shell.current
        page.hard.setValue(14)
        page.soft.setValue(11)
        page.detector.setCurrentIndex(page.detector.findData("off"))
        page.pause.setValue(-42)
        page.band.setValue(35)
        page.segments[STREAMING].click()
        self.assertFalse(page.settings().enabled)
        page.cycle(1)
        page.segments[SEGMENTED].click()
        self.assertEqual(page.soft.value(), 6)
        page.cycle(-1)
        self.assertEqual(page.soft.value(), 11)
        self.assertEqual(page.pause.value(), -42)
        self.assertFalse(Segmentation.path("soniox", self.home.root).exists())
        page.use.click()
        message, = self.sent
        self.assertEqual(message["name"], "segments-soniox")
        self.assertEqual(message["command"], "configure")
        self.assertEqual(message["settings"]["capture"]["band_percent"], 35)

    def test_reset_can_repair_invalid_saved_profile_without_writing_during_preview(self):
        path = Segmentation.path("soniox", self.home.root)
        path.parent.mkdir()
        path.write_text("corrupt")
        self.shell.open(Recognize)
        page = self.shell.current
        self.assertFalse(page.use.isEnabled())
        page.reset.click()
        self.assertTrue(page.use.isEnabled())
        self.assertEqual(page.soft.value(), 6)
        page.use.click()
        self.assertEqual(self.sent[0]["command"], "configure")
        self.assertEqual(path.read_text(), "corrupt")

    def test_mode_tabs_are_inert_until_a_catalog_arrives(self):
        self.session.data = {}
        self.shell.open(Recognize)
        for button in self.shell.current.segments.values():
            self.assertFalse(button.isEnabled())

    def test_unchanged_controls_only_switch_engine(self):
        self.shell.open(Recognize)
        page = self.shell.current
        page.use.click()
        self.assertEqual(self.sent, [{"command": "engine", "name": "segments-soniox"}])

    def test_history_is_plain_text_and_flag_hides_preview(self):
        raw = "Open <tag> red"
        result = "Open <tag> blue"
        history = self.session.history
        key = history.start(12, "soniox", "sample", raw)
        history.update(key, "Delivered", result)
        self.session.read_history()
        self.assertIn("&lt;tag&gt;", self.menu.preview.text())
        self.assertIn("line-through", self.menu.preview.text())
        self.assertIn("underline", self.menu.preview.text())
        self.assertIsNone(changes("large"*5000, "small")[1])
        for keep, hide, shown in ((True, True, False), (True, False, True), (False, False, False), (True, False, True)):
            self.menu.rows["Privacy"].click()
            page = self.shell.current
            self.assertIsInstance(page, Privacy)
            page.keep.setChecked(keep)
            page.hide_preview.setChecked(hide)
            page.save.click()
            self.assertIs(self.shell.current, self.menu)
            self.assertEqual(history.enabled(), keep)
            self.assertEqual(self.menu.clip.parentWidget().isHidden(), not shown)
            self.assertEqual(bool(self.menu.preview.text()), shown)
            self.assertEqual(self.menu.rows["Privacy"].value.text(),
                             "Saving dictations" if keep else "Not saving dictations")
        self.shell.open(HistoryPage)
        page = self.shell.current
        page.search.setText("red")
        self.assertEqual(page.text.toPlainText(), result)
        page.show_text("Original")
        self.assertEqual(page.text.toPlainText(), raw)
        page.search.setText("missing")
        self.assertIsNone(page.list.currentItem())
        self.assertFalse(page.text.toPlainText())

    def test_clear_only_completed_history_from_before_confirmation(self):
        history = self.session.history
        one, two, three = [history.start(n, "xai", None, "source") for n in range(3)]
        history.update(one, "Delivered")
        history.update(two, "Waiting", "edited")
        self.shell.open(HistoryPage)

        def approve(*args):
            history.update(two, "Kept in history")
            history.update(history.start(4, "xai", None, "new"), "Delivered")
            return True

        with patch.object(self.shell.current, "confirm", side_effect=approve):
            self.shell.current.clear_history()
        self.assertEqual(history.text(two), "edited")
        self.assertTrue(history.update(three, "Kept in history", "pending"))
        self.assertEqual([row["text"] for row in history.recent()], ["new", "pending", "edited"])

    def test_unrelated_result_does_not_reset_history_selection_or_compare_again(self):
        history = self.session.history
        one = history.start(1, "xai", None, "red")
        history.update(one, "Delivered", "blue")
        self.shell.open(HistoryPage)
        page = self.shell.current
        with patch("gruve.apps.controls.results.changes", wraps=changes) as compare:
            page.show_text("Changes")
            page.text.selectAll()
            history.start(2, "xai", None, "second")
            self.session.read_history()
            self.assertEqual(page.selected, one)
            self.assertTrue(page.text.textCursor().hasSelection())
            page.show_text("Result")
            page.show_text("Changes")
            compare.assert_called_once()

    def test_result_after_leaving_page_cannot_replace_the_new_page_hint(self):
        self.shell.open(Overlay)
        previous = self.shell.current
        self.shell.back()
        self.session._jobs[1] = (previous, None, None, None, None)
        hint = self.shell.footer.text()
        self.session._finished(1, None, "An old request failed")
        self.assertEqual(self.shell.footer.text(), hint)

    def test_departed_page_reports_late_writes_without_calling_its_widgets(self):
        self.shell.open(Overlay)
        old = self.shell.current
        self.shell.back()
        for error in ("", "Rejected"):
            callback = Mock()
            self.session._jobs[1] = (old, None, callback, callback, callback)
            self.session.changes[1] = "Settings"
            self.session._finished(1, None, error)
            callback.assert_not_called()
            self.assertFalse(self.session.changes)
            self.assertIn(error or "Done", self.shell.footer.text())

    def test_hold_includes_recording_identity_and_disables_after_commit(self):
        item = dict(id=5, started=1234, engine="xai", state="transcribing",
                    pipeline="idle", history_only=False, can_hold=True)
        self.session.data["queue"] = [item]
        self.shell.open(QueuePage)
        page = self.shell.current
        _, _, hold = page.jobs[(5, 1234)]
        hold.click()
        self.assertEqual(self.sent, [dict(command="hold", id=5, started=1234)])
        page.refresh(dict(queue=[dict(item, can_hold=False)]))
        self.assertTrue(hold.isHidden())
        page.refresh({})
        self.assertFalse(page.jobs)

    def test_action_pipeline_disables_delivery_and_decline_changes_nothing(self):
        self.home.select_preset(None)
        action = self.home.presets / "demo.action"
        action.write_text("#!/bin/sh\nexit 7\n")
        action.chmod(0o700)
        self.shell.open(Pipelines)
        page = self.shell.current
        page.load("demo.action")
        self.assertFalse(page.method.isEnabled())
        page.activate()
        self.assertFalse(page.decision.card.isHidden())
        page.decision.decline.click()
        self.assertIsNone(self.home.preset())
        self.assertFalse(self.sent)

    def test_missing_pipeline_is_not_silently_replaced_by_raw(self):
        self.home.active_preset.symlink_to(self.home.presets / "missing")
        self.shell.open(Pipelines)
        page = self.shell.current
        self.assertEqual(page.picker.currentData(), "missing")
        self.assertFalse(page.use.isEnabled())
        page.activate()
        self.assertEqual(self.home.preset(), "missing")

    def test_a_busy_listener_leaves_the_decision_to_the_recorder(self):
        action = self.home.presets / "demo.action"
        action.write_text("#!/bin/sh\nexit 7\n")
        action.chmod(0o700)
        for current, desired in ((None, "demo.action"), ("demo.action", None)):
            self.home.select_preset(current)
            recorder = Recorder(self.session)
            recorder.record(begun=1)
            self.shell.open(Pipelines)
            page = self.shell.current
            page.load(desired)
            self.assertIn("requires a new recording", page.decision.effect.text())
            page.activate()
            if desired:
                page.decision.approve.click()
            self.assertEqual(recorder.take.plan.preset, current)
            self.assertEqual(self.home.preset(), desired)
            self.assertIn("next recording", page.decision.message)
            self.shell.back()

    def test_pipeline_that_gains_an_action_requires_a_second_review(self):
        self.home.select_preset(None)
        folder = self.home.presets / "demo"
        folder.mkdir()
        self.shell.open(Pipelines)
        page = self.shell.current
        page.load("demo")
        action = folder / "later.action"
        action.write_text("#!/bin/sh\nexit 7\n")
        action.chmod(0o700)
        Recorder(self.session)
        page.activate()
        self.assertIsNone(self.home.preset())
        self.assertIn("Review it again", page.decision.message)
        page.activate()
        self.assertFalse(page.decision.card.isHidden())
        self.assertIsNone(self.home.preset())
        self.assertFalse(page.method.isEnabled())

    def test_the_recording_in_front_and_the_next_one_are_named_separately(self):
        for name in ("one", "two"):
            (self.home.presets / name).mkdir()
        self.home.select_preset("one")
        recorder = Recorder(self.session)
        self.session.changed.emit(self.session.data)
        self.assertTrue(self.menu.now.isHidden())
        self.assertEqual(self.menu.next.text(), "Next recording: one")
        recorder.record()
        self.home.select_preset("two")
        self.session.saved.emit()
        self.assertEqual(self.menu.now.text(), "Recording now: one")
        self.assertEqual(self.menu.next.text(), "Next: two")
        self.assertEqual(self.menu.rows["Post-processor"].value.text(), "two")
        recorder.advance(1)
        self.assertEqual(self.menu.now.text(), "Finishing now: one")
        recorder.finish()
        self.assertTrue(self.menu.now.isHidden())

    def test_long_names_while_recording_do_not_widen_the_page(self):
        names = ["cleanup-with-a-rather-long-name-" + end for end in ("one", "two")]
        for name in names:
            (self.home.presets / name).mkdir()
        self.home.select_preset(names[0])
        recorder = Recorder(self.session)
        recorder.record()
        self.assertTrue(self.menu.next.isHidden())  # The same one. The row below names it.
        self.home.select_preset(names[1])
        self.session.saved.emit()
        self.app.processEvents()
        self.assertEqual((self.menu.now.text(), self.menu.next.text()), (f"Recording now: {names[0]}", f"Next: {names[1]}"))
        self.assertEqual(self.menu.inner.width(), self.menu.viewport().width())
        for widget in (self.menu.now, self.menu.next, self.menu.more, self.menu.search, *self.menu.rows.values()):
            self.assertTrue(widget.isVisible(), widget)
            right = widget.mapTo(self.menu.viewport(), widget.rect().topRight()).x()
            self.assertLess(right, self.menu.viewport().width(), widget)

    def test_a_typed_pipeline_name_opens_it_for_review(self):
        (self.home.presets / "mail-functions").mkdir()
        for name in ("tidy-notes", "tidy-mail"):
            script = self.home.presets / name / "clean.py"
            script.parent.mkdir()
            script.write_text("#!/usr/bin/env python3\ndef transform(text): return text.strip()\n")
            script.chmod(0o700)
        self.session.saved.emit()
        self.home.select_preset("tidy-notes")
        self.menu.search.setText("mail")
        self.assertEqual([row.name for row in self.menu.matches()], ["tidy-mail"])
        self.assertTrue(self.menu.empty.isHidden())
        QTest.keyClick(self.menu.search, Qt.Key_Return)
        page = self.shell.current
        self.assertIsInstance(page, Pipelines)
        self.assertEqual(page.picker.currentData(), "tidy-mail")
        self.assertEqual(self.home.preset(), "tidy-notes")
        self.shell.back()
        self.menu.search.setText("nothing here")
        self.assertFalse(self.menu.matches())
        self.assertFalse(self.menu.empty.isHidden())

    def test_studio_and_edit_open_the_same_native_graph_for_the_active_folder(self):
        from ...post import studio
        graph = studio.example_copy(self.home, "tidy")
        self.home.select_preset(graph.parent.name)
        for words in ("studio", "scripts", "timeline"):
            self.menu.search.setText(words)
            self.assertIn(self.menu.rows["Studio"], self.menu.matches())
        self.menu.rows["Studio"].click()
        self.assertIsInstance(self.shell.current, Studio)
        self.assertEqual(self.shell.current.doc.path, graph)
        self.shell.back()
        self.menu.search.clear()
        self.menu.more.click()
        self.assertIsInstance(self.shell.current, Studio)
        self.assertEqual(self.shell.current.doc.path, graph)
        self.shell.back()
        self.assertIs(self.shell.current, self.menu)
        self.menu.search.setText("API keys")
        self.assertEqual(self.menu.matches(), [self.menu.rows["API keys"]])

    def test_read_aloud_settings_are_sent_only_on_apply(self):
        row = dict(id="local:bm_fable", name="Fable", style="Male", language_name="British",
                   defaults={"speed": 1, "initial_silence": 7})
        data = dict(choice=row["id"], tweaks={row["id"]: {"speed": 1.25}})
        with patch("gruve.apps.controls.voices.voices", return_value=(data, [row])), \
                patch("gruve.apps.controls.voices.choose_voice") as choose:
            self.shell.open(Voices)
            page = self.shell.current
            self.assertEqual(page.speed.value(), 125)
            page.describe(defaults=True)
            self.assertEqual(page.speed.value(), 100)
            choose.assert_not_called()
            page.apply()
            choose.assert_called_once_with(row["id"], row["defaults"])

    def test_assistant_does_not_launch_on_open(self):
        with patch("gruve.apps.controls.devices.assistant_state", return_value={REGULAR:"On", TRIAL:"Off"}), \
                patch("gruve.apps.controls.devices.order") as order:
            self.shell.open(Assistant)
            page = self.shell.current
            self.assertTrue(page.controls[TRIAL][1]["check"].isVisibleTo(page))
            self.assertTrue(page.controls[REGULAR][1]["talk"].isVisibleTo(page))
            with patch.object(page, "confirm", return_value=False):
                page.act(TRIAL, ["try"])
            order.assert_not_called()

    def test_number_one_routes_follow_live_independent_settings_and_hush_does_not_stop(self):
        live = dict(assistant=["hey groove", "hey groovy"], dictate="command home",
                    contextual_replies=True, submit=True, hush_key=True)
        state = {TRIAL: "Listening.", REGULAR: "Off", "hands_free": live}
        with patch("gruve.apps.controls.devices.assistant_state", return_value=state), \
                patch("gruve.apps.controls.devices.order") as order:
            self.shell.open(Assistant)
            page = self.shell.current
            self.assertIn("Hey Groovy", page.address.text())
            self.assertEqual(page.recording.text(), "Command Home")
            self.assertIn("Enter", page.signoff.text())
            self.assertFalse(page.regular_panel.isVisibleTo(page))
            hush = page.controls[TRIAL][1]["hush"]
            self.assertIn("Super+End", hush.text())
            hush.click()
            order.assert_called_once_with(TRIAL, ["hush"])
            live.update(submit=False, hush_key=False)
            page.loaded(state)
            self.assertNotIn("Enter", page.signoff.text())
            self.assertNotIn("Super+End", hush.text())

    def test_conversations_are_opened_renamed_and_found_from_the_keyboard(self):
        held = "The voice service has it open. NeoPi offers to read it or to fork it."
        found = [
            dict(id=2, title="Plan the trip", named=True, began="2026-12-30T10:00:00Z", open=True,
                 last_used="2026-12-31T09:00:00Z",
                 number_one=dict(id="aaaa-1", file="/s/a.jsonl", resume="npi-nightly --resume '/s/a.jsonl'", note=held),
                 epsilon=dict(id="bbbb-2", file="/s/b.jsonl", resume="npi-nightly --resume '/s/b.jsonl'")),
            dict(id=1, title="fix the build on the laptop", named=False, began="2026-12-28T02:15:31Z", open=False,
                 last_used="2026-12-29T02:15:31Z",
                 number_one=dict(id="cccc-3", file="/s/c.jsonl", resume="npi-nightly --resume '/s/c.jsonl'")),
        ]
        state = {TRIAL: "Listening.", REGULAR: "Off", "conversations": found}
        with patch("gruve.apps.controls.devices.assistant_state", return_value=state), \
                patch("gruve.apps.controls.devices.converse") as converse, \
                patch("gruve.apps.controls.devices.detach") as detach:
            self.shell.open(Assistant)
            page = self.shell.current
            panel = page.conversations
            self.assertTrue(panel.isVisibleTo(page))
            self.assertEqual(panel.rows.count(), 2)
            self.assertEqual(panel.chosen["id"], 2)
            self.assertEqual(panel.ids["number_one"].text(), "aaaa-1")
            self.assertEqual(panel.ids["epsilon"].text(), "bbbb-2")
            self.assertIn(held, panel.words.text())
            # The open one is not opened again.
            QTest.keyClick(panel.rows, Qt.Key_Return)
            converse.assert_not_called()
            QTest.keyClick(panel.rows, Qt.Key_Down)
            self.assertEqual(panel.ids["epsilon"].text(), "No session yet")
            QTest.keyClick(panel.rows, Qt.Key_Return)
            converse.assert_called_once_with(["conversations", "open", "#1"])
            converse.reset_mock()
            self.assertEqual(panel.chosen["id"], 1)
            QTest.keyClick(panel.rows, Qt.Key_F2)
            editor = panel.rows.itemWidget(panel.rows.currentItem())
            self.assertEqual(editor.text(), "")  # Her first words are not a title she chose.
            QTest.keyClicks(editor, "Laptop build")
            QTest.keyClick(editor, Qt.Key_Return)
            converse.assert_called_once_with(["conversations", "rename", "#1", "Laptop build"])
            converse.reset_mock()
            QTest.keyClick(panel.rows, Qt.Key_F2)
            QTest.keyClick(panel.rows.itemWidget(panel.rows.currentItem()), Qt.Key_Escape)
            converse.assert_not_called()
            self.assertIs(self.shell.current, page)
            panel.new.click()
            converse.assert_called_once_with(["fresh"])

            groups = panel.groups(panel.chosen)
            self.assertTrue(groups[0][0].name)
            self.assertEqual([item.title for item in groups[1]], ["Open", "Rename…"])
            self.assertEqual([group[0].title for group in groups[2:]], ["Number One", "Epsilon"])
            self.assertTrue(all(group[0].header for group in groups[2:]))
            self.assertFalse(any(item.enabled for item in groups[3][1:]))
            for group in groups:
                for item in group:
                    self.assertNotIn(".jsonl", item.title)
            by_title = {item.title: item for item in groups[2]}
            by_title["Copy session ID"].run()
            self.assertEqual(QApplication.clipboard().text(), "cccc-3")
            by_title["Copy terminal command"].run()
            self.assertEqual(QApplication.clipboard().text(), "npi-nightly --resume '/s/c.jsonl'")
            by_title["Open in a terminal"].run()
            command = detach.call_args.args[0]
            self.assertIn(command[0], conversations.TERMINALS)
            self.assertEqual(command[1:5], ["--title", command[2], "-e", "sh"])
            self.assertIn("npi-nightly --resume '/s/c.jsonl'", command[-1])
            menu = panel.menu()
            self.assertIsNotNone(menu)
            menu.close()
            self.assertEqual(len(panel.groups(panel.chosen, sessions_only=True)), 2)

            # Off: the list stays, for the terminal. A service that cannot list shows no panel.
            state[TRIAL] = "Off"
            page.loaded(state)
            self.assertFalse(panel.new.isEnabled())
            self.assertFalse(panel.groups(panel.chosen)[1][0].enabled)
            self.assertIn("Start Number One", panel.words.text())
            del state["conversations"]
            page.loaded(state)
            self.assertFalse(panel.isVisibleTo(page))

    def test_live_controls_only_operate_on_the_call_and_show_who_is_speaking(self):
        live = dict(wake="Epsilon Zero", voice="miko", backend="openai-codex/gpt-6.3-astra-fast",
                    thinking="low", model="gpt-live-1.2-codex", phase="ready")
        state = {TRIAL:"On", REGULAR:"Off", "hands_free":dict(hush_key=True), "live":live}
        with patch("gruve.apps.controls.devices.assistant_state", return_value=state), \
                patch("gruve.apps.controls.devices.order") as order:
            self.shell.open(Assistant)
            page = self.shell.current
            self.assertIn("Miko", page.call_details.text())
            self.assertIn("Astra Fast", page.call_details.text())
            self.assertEqual("Epsilon Zero", page.call_name.text())
            self.assertFalse(page.end_call.isVisibleTo(page))
            page.start_call.click()
            order.assert_called_once_with(TRIAL, ["live","start"])
            live.update(phase="listening")
            page.loaded(state)
            self.assertFalse(page.controls[TRIAL][1]["hush"].isVisibleTo(page))
            self.assertFalse(page.controls[TRIAL][1]["off"].isVisibleTo(page))
            self.assertFalse(page.routes.parentWidget().isVisibleTo(page))
            self.assertIn("Super+End",page.call_hint.text())
            page.mute_call.click()
            order.assert_called_with(TRIAL, ["live","mute"])
            live.update(phase="muted")
            page.loaded(state)
            page.mute_call.click()
            order.assert_called_with(TRIAL, ["live","unmute"])
            page.end_call.click()
            order.assert_called_with(TRIAL, ["live","stop"])
            live.update(phase="ending")
            page.loaded(state)
            self.assertFalse(page.end_call.isEnabled())
            self.assertTrue(page.start_call.isHidden())
            state.pop("live")
            page.loaded(state)
            self.assertTrue(page.call_card.isHidden())
            self.assertTrue(page.routes.parentWidget().isVisibleTo(page))
            self.assertTrue(page.controls[TRIAL][1]["hush"].isVisibleTo(page))

    def test_live_buffer_revises_both_roles_and_clears_after_hangup(self):
        from .live import Transcript
        view = Transcript()
        self.addCleanup(view.deleteLater)
        def put(role, speaker, text, final=False):
            view.put(dict(source=role, speaker=speaker, turn=1, text=text, final=final))
        put("user", "You", "Please find the")
        put("assistant", "Miko", "Mm-hmm.", True)
        put("user", "You", "Please find the café. 🍵", True)
        put("backend", "Epsilon", "A short\nanswer.")
        put("backend", "Epsilon", "A complete\nanswer.", True)
        text = view.toPlainText()
        self.assertEqual(text.count("You"), 1)
        self.assertEqual(text.count("Miko"), 1)
        self.assertIn("café. 🍵", text)
        self.assertNotIn("short",text)
        self.assertIn("A complete\nanswer.",text)
        self.assertNotIn("▏",text)
        view.listen(False)
        self.assertFalse(view.toPlainText())
        self.assertEqual(view.blocks, {})

    def test_debug_view_uses_original_bytes_and_keeps_tags_inert(self):
        from .live import Handoffs
        self.shell.open(Handoffs)
        page = self.shell.current
        record = dict(id=2, ids=[1,2], payload="<input>  Open a new call  </input>\r\n",
                      bytes=34, sha256="abc", matches_provider_input=True)
        page.display(record)
        self.assertIn("<input>  Open a new call  </input>",page.raw.toPlainText())
        self.assertTrue(page.raw.isReadOnly())
        self.assertIn("matches",page.proof.text())
        page.changed(dict(handoffs=0))
        self.assertFalse(page.raw.toPlainText())
        self.assertFalse(page.export.isEnabled())

    def test_stop_available_during_order_and_no_repeat_on_lost_receipt(self):
        with patch("gruve.apps.controls.devices.assistant_state", return_value={REGULAR:"Off", TRIAL:"On"}):
            self.shell.open(Assistant)
        page = self.shell.current
        page.typed.setText("say hi")
        with patch.object(page, "run") as run:
            page.submit()
            page.submit()
            run.assert_called_once()
            self.assertFalse(page.can_leave())
            self.assertTrue(page.controls[TRIAL][1]["stop"].isEnabled())
            task = run.call_args
            with patch("gruve.apps.controls.devices.order", return_value=12) as send:
                self.assertEqual(task.args[0](), 12)
                send.assert_called_once_with(TRIAL, ["say", "say hi"])
            page.controls[TRIAL][1]["stop"].click()
            with patch("gruve.apps.controls.devices.order") as stop:
                run.call_args.args[0]()
                stop.assert_called_once_with(TRIAL, ["stop"])
            task.kwargs["failed"]("No receipt. The order may be running.")
            task.kwargs["finally_"]()
            self.assertTrue(page.can_leave())
            self.assertFalse(page.typed.text())
            self.assertIn("may be running", self.shell.footer.text())
