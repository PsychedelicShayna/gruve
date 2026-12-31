"""Choose, review and apply pipelines with the real rules, a synthetic library and no recorder."""
import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPoint, QRect, Qt
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from . import home as menu_module
from . import launcher_apply, launcher_studio
from .launcher_apply import ApplyPage
from .launcher_stand_in import Recorder
from .launcher_status import destination, disclosure, landing
from .launcher_studio import StudioHome
from .pipelines import Pipelines
from .session import Session
from .timeline import Timeline
from .ui import Page, Shell
from ...service.pipeline import Home
from ...shape.filters import chain
from ...shape.filters.studio_fixture import populate

ENTER, SHIFT = Qt.Key_Return, Qt.ShiftModifier


class Stub(Page):
    """Stands in for the timeline, which has its own tests."""
    title = "Timeline"

    def __init__(self, shell, name, owner, *, python=False):
        super().__init__(shell)
        self.name, self.owner, self.python = name, owner, python


class LauncherCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(self.root/"config")
        populate(self.home)
        for name, content in (("live", '[{"type":"luna","mode":"preview","repairs":false,"context":true}]'),
                              ("tidy", '[{"type":"trim"}]')):
            (self.home.presets/name).mkdir()
            chain.manifest(self.home.presets/name).write_text(f'{{"version":1,"stages":{content}}}')
        action = self.home.presets/"demo.action"
        action.write_text("#!/bin/sh\nexit 7\n")
        action.chmod(0o700)
        self.home.select_preset("cleanup-luna")
        self.session = Session(self.home, self.root, self.root/"state.json")
        self.session.run = self.inline
        self.recorder = Recorder(self.session)
        self.enterContext(patch("gruve.apps.controls.timeline.Timeline", Stub))
        self.enterContext(patch.object(menu_module, "assistant_state", return_value={}))
        self.enterContext(patch.object(menu_module, "assistant_name", return_value="Off"))
        self.enterContext(patch.object(menu_module, "current_voice", return_value="Fable"))
        self.enterContext(patch.object(menu_module, "phone_status", return_value="Unavailable"))
        self.shell = Shell(self.session)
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

    def open(self, kind, *args, **kwargs):
        self.shell.open(kind, *args, **kwargs)
        self.shell.show()
        return self.shell.current

    def chooser(self, name=None):
        page = self.open(Pipelines)
        if name:
            page.load(name)
        return page

    def marks(self, page, name):
        rows = (page.picker.item(i).data(Qt.UserRole) for i in range(page.picker.count()))
        return [text for row in rows if not isinstance(row, str) and row.name == name for text, _ in row.marks]


class ApplyTests(LauncherCase):
    def test_reviewing_changes_nothing_and_enter_applies_to_the_next_recording(self):
        page = self.chooser()
        self.assertEqual(page.use.text(), "In use")
        self.assertFalse(page.use.isEnabled())
        page.load("cleanup-haiku")
        self.assertEqual(page.decision.effect.text(), "Used from your next recording.")
        self.assertIn("Anthropic instead of OpenAI", page.decision.words.text())
        self.assertTrue(page.decision.next_only.isHidden())
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["Not applied"])
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.assertFalse(self.recorder.sent)
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        message, = self.recorder.applied
        self.assertIsNone(message["current"])
        self.assertEqual(page.decision.message, "cleanup-haiku handles your next recording.")
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["In use"])

    def test_before_any_step_enter_switches_this_recording_too(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        self.assertEqual(page.decision.effect.text(), "This recording can still switch.")
        self.assertTrue(page.use.text().startswith("Apply now"))
        self.assertFalse(page.decision.next_only.isHidden())
        self.assertEqual(self.home.preset(), "cleanup-luna")
        QTest.keyClick(page.search, ENTER)
        message, = self.recorder.applied
        self.assertEqual(message["current"], dict(id=1, started=1001.5))
        self.assertTrue(message["keep_delivery"])
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-haiku")
        self.assertEqual(page.decision.message, "cleanup-haiku handles this recording and later ones.")
        self.assertIn("was cleanup-luna", page.strip.now.accessibleName())
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["In use"])

    def test_shift_enter_leaves_this_recording_alone_and_names_both(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        QTest.keyClick(page.search, ENTER, SHIFT)
        message, = self.recorder.applied
        self.assertIsNone(message["current"])
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-luna")
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertIn("This recording keeps cleanup-luna", page.decision.message)
        self.assertEqual(self.marks(page, "cleanup-luna"), ["Recording now"])
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["Next recording"])
        self.assertTrue(page.strip.now.accessibleName().startswith("Recording now: cleanup-luna"))
        self.assertTrue(page.strip.next.accessibleName().startswith("Next recording: cleanup-haiku"))
        # The next recording is settled. This one can still follow it.
        self.assertTrue(page.use.text().startswith("Apply now"))
        self.assertTrue(page.decision.next_only.isHidden())

    def test_shift_enter_means_the_same_from_the_focused_apply_button(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        page.use.setFocus()
        QTest.keyClick(page.use, ENTER, SHIFT)
        self.assertIsNone(self.recorder.applied[0]["current"])

    def test_a_matching_first_step_switches_the_remaining_steps(self):
        self.home.select_preset("cleanup-haiku")
        self.recorder.record(begun=1)
        page = self.chooser("parent")
        self.assertEqual(page.decision.effect.text(), "Step 1 is the same. This recording can switch from step 2.")
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.recorder.take.plan.preset, "parent")
        self.assertIn("this recording from step 2", page.decision.message)

    def test_too_late_says_why_and_lands_on_the_next_recording(self):
        self.recorder.record(begun=1)
        page = self.chooser("cleanup-haiku")
        self.assertEqual(page.decision.effect.text(), "This recording keeps cleanup-luna. Step 1 has already started.")
        self.assertTrue(page.use.text().startswith("Apply to next recording"))
        self.assertTrue(page.decision.next_only.isHidden())
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-luna")
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(page.decision.effect.text(), "Set for your next recording.")
        self.assertFalse(page.use.isEnabled())
        self.assertEqual(self.marks(page, "cleanup-luna"), ["Finishing now"])

    def test_a_step_that_starts_during_the_click_is_reported_not_hidden(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        self.recorder.before = lambda: setattr(self.recorder.take, "begun", 1)
        landed = []
        page.decision.landed.connect(landed.append)
        page.use.click()
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-luna")
        self.assertTrue(landed[0]["late"])
        self.assertIn("Step 1 has already started", landed[0]["text"])

    def test_progress_updates_the_effect_without_another_review(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        self.assertIn("can still switch", page.decision.effect.text())
        with patch.object(launcher_apply, "inspect") as review:
            self.recorder.advance(1)
            self.assertIn("already started", page.decision.effect.text())
            self.recorder.finish()
            self.assertEqual(page.decision.effect.text(), "Used from your next recording.")
            review.assert_not_called()
        self.assertTrue(all(message["preview"] for message in self.recorder.sent))
        self.assertTrue(page.strip.now.isHidden())

    def test_a_file_changed_after_review_is_never_applied_unseen(self):
        page = self.chooser("cleanup-haiku")
        script = self.home.presets/"cleanup-haiku"/"10-cleanup.py"
        script.write_text(script.read_text() + "\n# changed elsewhere\n")
        page.use.click()
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.assertIn("changed. Review it again", page.decision.message)
        page.use.click()
        self.assertEqual(self.home.preset(), "cleanup-haiku")


class ConsentTests(LauncherCase):
    def test_luna_shows_its_full_disclosure_and_a_stray_enter_declines(self):
        page = self.chooser("live")
        self.assertTrue(page.decision.card.isHidden())
        QTest.keyClick(page.search, ENTER)
        self.assertFalse(page.decision.card.isHidden())
        self.assertEqual(page.decision.terms.text(), page.decision.review.choice["consent"])
        self.assertIn("OpenAI", page.decision.terms.text())
        self.assertIn("separate Preview window", page.decision.terms.text())
        self.assertIs(self.shell.focusWidget(), page.decision.decline)
        QTest.keyClick(page.decision.decline, ENTER)
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.assertFalse(self.recorder.applied)
        self.assertIs(self.shell.focusWidget(), page.search)

    def test_approval_pins_the_recording_she_reviewed(self):
        self.recorder.record()
        page = self.chooser("live")
        page.use.click()
        self.recorder.finish()
        self.recorder.record()
        self.assertFalse(page.decision.card.isHidden())
        page.decision.approve.click()
        message, = self.recorder.applied
        self.assertEqual(message["current"]["id"], 1)
        self.assertTrue(message["allow_luna"] and message["separate_preview"])
        self.assertFalse(message["allow_action"])
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-luna")
        self.assertIn("no longer in front", page.decision.message)
        self.assertTrue(self.home.resolve().separate_preview)

    def test_a_command_needs_consent_and_replaces_delivery(self):
        page = self.chooser("demo.action")
        self.assertFalse(page.method.isEnabled())
        page.use.click()
        self.assertIn("demo.action runs as you", page.decision.terms.text())
        self.assertIn("Nothing is pasted", page.decision.terms.text())
        self.assertEqual(self.home.preset(), "cleanup-luna")
        page.decision.approve.click()
        self.assertTrue(self.recorder.applied[0]["allow_action"])
        self.assertEqual(self.home.preset(), "demo.action")

    def test_choosing_another_pipeline_withdraws_the_question(self):
        page = self.chooser("live")
        page.use.click()
        page.load("cleanup-haiku")
        self.assertTrue(page.decision.card.isHidden())
        page.use.click()
        self.assertFalse(self.recorder.applied[0]["allow_luna"])

    def test_unapproved_luna_in_use_can_be_approved_again(self):
        self.home.select_preset("live")
        (self.home.root/".luna-choice").unlink()
        page = self.chooser()
        self.assertTrue(page.use.isEnabled())
        page.use.click()
        page.decision.approve.click()
        self.assertEqual(self.home.resolve().preset, "live")
        self.assertEqual(page.use.text(), "In use")


class ChoiceTests(LauncherCase):
    def test_off_is_a_switch_and_never_a_folder(self):
        page = self.chooser()
        self.assertNotIn(None, page.picker.names())
        self.assertFalse(any("off" in name.casefold() for name in page.picker.names()))
        page.process.click()
        self.assertIsNone(page.picker.currentData())
        self.assertTrue(page.process.staged)
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.assertIn("arrive as recognized", page.decision.words.text())
        QTest.keyClick(page.search, ENTER)
        self.assertIsNone(self.home.preset())
        self.assertEqual(page.decision.message, "Processing is off for your next recording and later ones.")
        page.process.click()
        self.assertEqual(page.picker.currentData(), "cleanup-luna")
        self.assertIsNone(self.home.preset())
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.home.preset(), "cleanup-luna")

    def test_off_can_reach_the_recording_in_front(self):
        self.recorder.record()
        page = self.chooser()
        page.process.click()
        page.use.click()
        self.assertIsNone(self.recorder.take.plan.preset)
        self.assertEqual(page.decision.message, "Processing is off for this recording and later ones.")

    def test_delivery_is_chosen_here_only_while_processing_is_off(self):
        self.recorder.record()
        page = self.chooser()
        self.assertFalse(page.method.isVisible() or page.method.isEnabled())
        self.assertEqual(page.picker.entry().end, "Ctrl + Shift + V")
        self.assertIn("Delivery · Ctrl + Shift + V", page.picker.currentItem().text())
        page.process.click()
        self.assertTrue(page.method.isVisible() and page.method.isEnabled())
        page.method.setCurrentIndex(page.method.findData("type"))
        self.assertEqual(self.home.input_method(), "ctrl-shift-v")
        page.use.click()
        self.assertFalse(self.recorder.applied[0]["keep_delivery"])
        self.assertEqual((self.home.preset(), self.home.input_method()), (None, "type"))
        self.assertEqual((self.recorder.take.plan.preset, self.recorder.take.plan.method), (None, "type"))
        self.assertIn("delivered with Type the text", page.decision.message)

    def test_a_method_staged_for_raw_words_is_dropped_with_the_switch(self):
        page = self.chooser()
        page.process.click()
        page.method.setCurrentIndex(page.method.findData("type"))
        page.load("cleanup-haiku")
        self.assertFalse(page.method.isVisible())
        page.use.click()
        self.assertTrue(self.recorder.applied[0]["keep_delivery"])
        self.assertEqual(self.home.input_method(), "ctrl-shift-v")
        page.process.click()
        self.assertEqual(page.method.currentData(), "ctrl-shift-v")

    def test_a_method_changed_in_the_timeline_is_not_undone_by_the_switch(self):
        page = self.chooser()
        self.home.activate_input("type")  # The timeline's Deliver step saves at once.
        page.process.click()
        self.assertEqual(page.method.currentData(), "type")
        page.use.click()
        self.assertTrue(self.recorder.applied[0]["keep_delivery"])
        self.assertEqual((self.home.preset(), self.home.input_method()), (None, "type"))

    def test_a_chooser_under_the_timeline_asks_again_only_when_she_returns(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        page.edit.click()
        asked = len(self.recorder.sent)
        for begun in (1, 2):
            self.recorder.advance(begun)
        self.assertEqual(len(self.recorder.sent), asked)
        self.shell.back()
        self.assertEqual(len(self.recorder.sent), asked + 1)
        self.assertIn("already started", page.decision.effect.text())

    def test_keyboard_filters_moves_and_clears_without_applying(self):
        page = self.chooser()
        QTest.keyClicks(page.search, "haiku")
        self.assertEqual(page.picker.names(), ["cleanup-haiku", "parent"])
        self.assertEqual(page.picker.currentData(), "cleanup-haiku")
        QTest.keyClick(page.search, Qt.Key_Down)
        self.assertEqual(page.picker.currentData(), "parent")
        page.picker.setFocus()
        QTest.keyClick(page.picker, Qt.Key_Space)
        self.assertFalse(self.recorder.applied)
        page.search.setFocus()
        QTest.keyClick(page.search, Qt.Key_Escape)
        self.assertIs(self.shell.current, page)
        self.assertGreater(len(page.picker.names()), 5)
        self.assertEqual(page.picker.currentData(), "parent")
        page.search.setText("no such pipeline")
        self.assertFalse(page.use.isEnabled())
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.home.preset(), "cleanup-luna")

    def test_a_broken_pipeline_explains_itself_and_still_opens(self):
        page = self.chooser("broken")
        self.assertIn("Missing pipeline · missing", page.decision.effect.text())
        self.assertFalse(page.use.isEnabled())
        page.edit.click()
        self.assertEqual((self.shell.current.name, self.shell.current.owner), ("broken", page))

    def test_an_outside_change_moves_the_next_recording_only_on_screen(self):
        page = self.chooser("tidy")
        self.home.select_preset("cleanup-haiku")
        page.sync()
        self.assertIn("cleanup-haiku", page.strip.next.accessibleName())
        self.assertEqual(page.picker.currentData(), "tidy")
        self.assertFalse(self.recorder.applied)

    def test_known_destinations_are_named_and_scripts_are_never_called_local(self):
        custom, cloud, local = ([dict(name="x/10.py", kind="custom")],
                                [dict(name="a", kind="provider", provider="anthropic", model="m")],
                                [dict(name="trim", kind="builtin")])
        self.assertEqual([destination(s) for s in (custom, cloud, local, cloud + custom, [])],
                         ["Your scripts", "Anthropic", "Stays here", "Anthropic + scripts", "No steps"])
        self.assertIn("can’t tell", disclosure(custom))
        self.assertIn("elsewhere", disclosure(cloud + custom))
        self.assertIn("no longer", disclosure(local, cloud))
        self.assertNotIn("this computer", disclosure(custom))
        self.assertEqual(landing(None, None, dict(applied="next")), "Processing is off for your next recording and later ones.")


class SlowTests(LauncherCase):
    """Answers can arrive late, in any order or not at all."""
    def setUp(self):
        super().setUp()
        self.waiting = []
        self.session.run = lambda task, done=None, **kw: self.waiting.append(lambda: self.inline(task, done, **kw))
        self.recorder.later = self.waiting

    def flush(self):
        while self.waiting:
            self.waiting.pop(0)()

    def test_an_early_enter_belongs_to_the_choice_it_was_pressed_on(self):
        page = self.chooser()
        self.flush()
        page.load("cleanup-haiku")
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.flush()
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        page.load("tidy")
        QTest.keyClick(page.search, ENTER)
        page.load("parent")
        self.flush()
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_a_late_forecast_for_another_choice_is_ignored(self):
        self.recorder.record()
        page = self.chooser()
        self.flush()
        page.load("cleanup-haiku")
        while not self.recorder.sent or self.recorder.sent[-1]["name"] != "cleanup-haiku":
            self.waiting.pop(0)()
        stale = self.waiting.pop()
        page.load("tidy")
        stale()
        self.assertIsNone(page.decision.forecast)
        self.assertFalse(page.use.isEnabled())
        self.flush()
        self.assertTrue(page.use.isEnabled())

    def test_one_apply_at_a_time(self):
        page = self.chooser("cleanup-haiku")
        self.flush()
        page.use.click()
        page.decision.apply()
        QTest.keyClick(page.search, ENTER)
        self.assertEqual(len(self.recorder.applied), 1)
        self.assertEqual(page.decision.effect.text(), "Applying…")
        self.flush()
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_offline_changes_the_next_recording_but_not_a_busy_recorder(self):
        self.session.data = {}
        page = self.chooser("cleanup-haiku")
        self.flush()
        with chain.scripts_in_use(self.home):
            page.use.click()
            self.flush()
            self.assertEqual(self.home.preset(), "cleanup-luna")
            self.assertTrue(page.decision.message)
        page.use.click()
        self.flush()
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertFalse(self.recorder.sent)


class TimelineOwnerTests(LauncherCase):
    def test_apply_explains_graph_delivery_instead_of_repeating_the_filename(self):
        from ...post.studio import make_processor
        name = make_processor(self.home, "Journal").owner
        self.recorder.record()
        page = self.chooser(name)
        row = page.picker.entry()
        self.assertEqual(row.spoken().count(name), 1)
        self.assertIn("Delivery · Paste if requested", row.spoken())
        self.assertIn("Python graph", row.spoken())
        page.apply_named(name)
        sheet = self.shell.current
        self.assertIsInstance(sheet, ApplyPage)
        self.assertEqual(sheet.title, "Apply post-processor")
        self.assertIn("paste", sheet.steps.text())
        self.assertNotIn(name, sheet.steps.text())
        sheet.decision.next_only.click()
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-luna")
        self.assertEqual(self.home.preset(), name)

    def test_edit_opens_studio_for_a_graph_that_cannot_run(self):
        from ...post.studio import make_processor
        make_processor(self.home, "Journal").path.write_text("said = source(")
        page = self.chooser("Journal")
        self.assertIn("main.graph.py", page.rows["Journal"]["error"])
        with patch.object(self.shell, "open") as opened:
            page.editor()
        (screen, name), _ = opened.call_args
        self.assertEqual((screen.__name__, name), ("Studio", "Journal"))

    def test_a_grouped_graph_is_listed_by_its_folder_and_described_once(self):
        from ...post import studio
        (self.home.presets/"Letters").mkdir()
        name = studio.make_processor(self.home, "Formal", folder=self.home.presets/"Letters").owner
        self.assertEqual(name, "Letters/Formal")
        page = self.chooser(name)
        self.assertEqual(page.picker.entry().name, name)
        self.assertEqual(page.picker.entry().steps, "Python graph")

    def test_apply_named_lands_at_once_when_nothing_needs_a_decision(self):
        page = self.chooser()
        page.edit_named("cleanup-haiku")
        timeline, results = self.shell.current, []
        page.apply_named("cleanup-haiku", results.append)
        self.assertIs(self.shell.current, timeline)
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(results[0]["applied"], "next")
        self.assertIn("next recording", self.shell.footer.text())
        page.apply_named("cleanup-haiku")
        self.assertIn("already in use", self.shell.footer.text())
        self.assertEqual(len(self.recorder.applied), 1)

    def test_apply_named_offers_the_choice_during_a_recording_and_returns(self):
        self.recorder.record()
        page = self.chooser()
        page.edit_named("cleanup-haiku")
        timeline, results = self.shell.current, []
        page.apply_named("cleanup-haiku", results.append)
        sheet = self.shell.current
        self.assertIsInstance(sheet, ApplyPage)
        self.assertFalse(self.recorder.applied)
        QTest.keyClick(sheet.decision.use, ENTER)
        self.assertIs(self.shell.current, timeline)
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-haiku")
        self.assertEqual(results[0]["applied"], "current")
        self.assertIn("this recording", self.shell.footer.text())

    def test_apply_named_asks_for_luna_and_esc_changes_nothing(self):
        page = self.chooser()
        page.edit_named("live")
        timeline = self.shell.current
        page.apply_named("live")
        sheet = self.shell.current
        sheet.decision.use.click()
        self.assertFalse(sheet.decision.card.isHidden())
        self.shell.back()
        self.assertIs(self.shell.current, timeline)
        self.assertEqual(self.home.preset(), "cleanup-luna")

    def test_owner_reload_keeps_the_choice(self):
        page = self.chooser("tidy")
        page.load(page.picker.currentData())
        self.assertEqual(page.picker.currentData(), "tidy")
        with patch.object(page, "launch") as launch:
            page.studio(True, "cleanup-haiku")
            page.studio(False)
        self.assertEqual([call.args[0] for call in launch.call_args_list],
                         [["studio", "--python", "--", "cleanup-haiku"], ["studio", "--", "tidy"]])


class RealTimelineTests(LauncherCase):
    """The same paths with the real timeline instead of its stand-in."""
    def setUp(self):
        super().setUp()
        self.enterContext(patch("gruve.apps.controls.timeline.Timeline", Timeline))

    def test_its_apply_button_lands_at_once_when_nothing_is_recording(self):
        page = self.open(StudioHome)
        page.search.setText("parent")
        QTest.keyClick(page.search, ENTER)
        timeline = self.shell.current
        self.assertIsInstance(timeline, Timeline)
        self.assertTrue(timeline.apply.isVisible())
        timeline.apply.click()
        self.assertIs(self.shell.current, timeline)
        self.assertEqual(self.home.preset(), "parent")
        self.assertIn("next recording", self.shell.footer.text())
        self.assertFalse(timeline.apply.isVisible())

    def test_its_apply_button_offers_the_recording_in_front(self):
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        page.edit.click()
        studio = self.shell.current
        self.assertEqual(studio.doc.owner, "cleanup-haiku")
        self.assertEqual(studio.doc.path, self.home.presets/"cleanup-haiku"/"10-cleanup.py")
        studio.apply_button.click()
        for _ in range(100):
            if self.shell.current is not studio:
                break
            QTest.qWait(15)
        self.assertIsInstance(self.shell.current, ApplyPage)
        self.assertEqual(self.home.preset(), "cleanup-luna")
        QTest.keyClick(self.shell.current.decision.use, ENTER)
        self.assertIs(self.shell.current, studio)
        self.assertEqual(self.recorder.take.plan.preset, "cleanup-haiku")
        self.assertFalse(studio.apply_button.isEnabled())
        self.shell.back()
        self.assertIs(self.shell.current, page)
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["In use"])

    def test_the_rows_follow_a_method_chosen_in_its_deliver_step(self):
        page = self.chooser("cleanup-haiku")
        page.edit_named("cleanup-haiku")
        self.shell.current.set_delivery("type")
        self.shell.back()
        self.assertEqual(self.home.input_method(), "type")
        self.assertEqual(page.picker.entry().end, "Type the text")
        self.assertIn("Type the text", page.strip.next.accessibleName())
        self.assertFalse(self.recorder.applied)


class StudioTests(LauncherCase):
    def test_everything_is_listed_by_what_it_is(self):
        page = self.open(StudioHome)
        rows = [page.picker.item(i).data(Qt.UserRole) for i in range(page.picker.count())]
        order = [row if isinstance(row, str) else row.name for row in rows]
        self.assertLess(order.index("Pipelines"), order.index("cleanup-haiku"))
        self.assertLess(order.index("Shared scripts"), order.index("disguised.py"))
        self.assertGreater(order.index("broken"), order.index("Needs attention"))
        self.assertGreater(order.index("shared.py"), order.index("Needs attention"))
        self.assertEqual(set(page.picker.names()), set(self.home.preset_names()))
        page.picker.show_entries([row for row in rows], "cleanup-haiku")
        page.describe()
        self.assertIn("Also runs inside parent", page.about.text())
        self.assertEqual(page.place.text(), "presets/cleanup-haiku")
        page.search.setText("system-prompt.md")
        self.assertIn("cleanup-haiku", page.picker.names())
        self.assertNotIn("tidy", page.picker.names())

    def test_enter_opens_and_shift_enter_applies(self):
        page = self.open(StudioHome)
        page.search.setText("cleanup-haiku")
        QTest.keyClick(page.search, ENTER)
        self.assertEqual((self.shell.current.name, self.shell.current.owner), ("cleanup-haiku", page))
        self.shell.back()
        QTest.keyClick(page.search, ENTER, SHIFT)
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(self.marks(page, "cleanup-haiku"), ["In use"])
        page.search.setText("broken")
        self.assertTrue(page.open_button.text().startswith("Repair"))
        self.assertFalse(page.apply_button.isEnabled())

    def test_a_named_entry_opens_directly_and_shared_python_opens_its_code(self):
        self.open(StudioHome, "tidy")
        self.assertEqual(self.shell.current.name, "tidy")
        page = self.shell.current.owner
        self.shell.back()
        self.assertIs(self.shell.current, page)
        self.assertEqual(page.picker.currentData(), "tidy")
        page.search.setText("shared.py")
        page.open_entry()
        self.assertTrue(self.shell.current.python)

    def test_create_duplicate_rename_remove_and_restore(self):
        page = self.open(StudioHome)
        names = iter(("notes", "notes-two", "notes-three"))
        with patch.object(launcher_studio.QInputDialog, "getText", side_effect=lambda *a, **k: (next(names), True)):
            page.new()
            self.assertEqual(self.shell.current.name, "notes")
            self.shell.back()
            page.duplicate()
            self.assertEqual(page.picker.currentData(), "notes-two")
            page.rename()
        self.assertEqual(page.picker.currentData(), "notes-three")
        self.assertNotIn("notes-two", self.home.preset_names())
        with patch.object(page, "confirm", return_value=False):
            page.trash()
        self.assertIn("notes-three", self.home.preset_names())
        with patch.object(page, "confirm", return_value=True):
            page.trash()
        self.assertNotIn("notes-three", self.home.preset_names())
        receipt, = page.trashed
        page.restore(receipt)
        self.assertIn("notes-three", page.picker.names())
        self.assertEqual(self.home.preset(), "cleanup-luna")
        self.assertFalse(page.trashed)

    def test_the_pipeline_in_use_is_not_renamed_or_removed(self):
        page = self.open(StudioHome)
        with patch.object(page, "confirm", return_value=True):
            page.trash()
        self.assertIn("Switch to another pipeline", self.shell.footer.text())
        self.assertIn("cleanup-luna", self.home.preset_names())

    def test_each_text_pipeline_names_how_it_is_delivered(self):
        page = self.open(StudioHome)
        rows = {row.name: row.end for i in range(page.picker.count())
                if not isinstance(row := page.picker.item(i).data(Qt.UserRole), str)}
        self.assertEqual(rows["cleanup-haiku"], "Ctrl + Shift + V")
        self.assertEqual(rows["demo.action"], "Runs demo.action")
        self.assertFalse(rows["broken"])
        self.home.activate_input("type")
        page.reload()
        self.assertEqual(page.picker.entry().end, "Type the text")


class SmallScreenTests(LauncherCase):
    def visible(self, page, widget):
        self.app.processEvents()
        corner = widget.mapTo(page.viewport(), QPoint(0, 0))
        return page.viewport().rect().contains(QRect(corner, widget.size()))

    def test_actions_stay_in_view_on_a_small_or_zoomed_screen(self):
        self.shell.screen_area = QRect(0, 0, 900, 620)
        self.recorder.record()
        page = self.chooser("cleanup-haiku")
        self.assertLessEqual(self.shell.height(), 620)
        for widget in (page.strip, page.use, page.decision.next_only, page.edit, page.create):
            self.assertTrue(self.visible(page, widget), widget)
        page.process.click()
        for widget in (page.use, page.method):
            self.assertTrue(self.visible(page, widget), widget)
        page.load("live")
        page.use.click()
        self.assertTrue(self.visible(page, page.decision.decline))
        self.assertTrue(self.visible(page, page.decision.approve))
        page = self.open(StudioHome)
        for widget in (page.open_button, page.apply_button, page.more):
            self.assertTrue(self.visible(page, widget), widget)


class RealSessionTests(LauncherCase):
    def test_worker_results_arrive_through_the_real_session(self):
        del self.session.run  # Use the class's own threads. The recorder's answers stay local.

        def wait(ready):
            until = time.monotonic() + 8
            while not ready():
                self.app.processEvents()
                time.sleep(.004)
                self.assertLess(time.monotonic(), until)

        page = self.chooser("cleanup-haiku")
        wait(lambda: page.rows and page.decision.ready)
        page.use.click()
        wait(lambda: not self.session._jobs)  # The library is read again after a change.
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertIn("Anthropic", page.picker.currentItem().text())


if __name__ == "__main__":
    unittest.main()
