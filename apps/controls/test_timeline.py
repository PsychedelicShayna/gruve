"""Use real controls and the production manifest format without any running service."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, Qt
    from PySide6.QtGui import QTextCursor
    from PySide6.QtWidgets import QApplication
    from PySide6.QtTest import QTest
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from .pipelines import Pipelines
from .session import Session
from .timeline import Timeline
from .ui import Shell
from ...service.pipeline import Home
from ...shape.filters import chain


class TimelineTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = home = Home(root/"config")
        home.ensure()
        (home.presets/"my-test").mkdir()
        self.script = home.presets/"my-test"/"10-words.py"
        self.script.write_text("#!/usr/bin/env python3\nraise RuntimeError('Never run this')\n")
        self.script.chmod(0o700)
        (home.presets/"after").mkdir()
        (home.presets/"demo.action").write_text("#!/bin/sh\nexit 9\n")
        (home.presets/"demo.action").chmod(0o700)
        home.select_preset("my-test")
        self.session = s = Session(home, root/"run", root/"state")
        s.run = self.run_in_test
        s.data = dict(engine="segments-soniox", state="idle", queue=[])
        self.shell = shell = Shell(s)
        shell.open(Pipelines)
        self.picker = shell.current
        shell.show()
        self.addCleanup(self.close)
        self.picker.editor()
        self.timeline = shell.current
        self.assertIsInstance(self.timeline, Timeline)
        self.assertEqual(self.timeline.chart.key, 0)

    def close(self):
        with patch("gruve.apps.controls.ui.Page.confirm", return_value=True):
            self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def run_in_test(self, task, done=None, *, finally_=None, failed=None, **kwargs):
        try:
            value = task()
        except (OSError, ValueError) as error:
            (failed or self.shell.warn)(str(error))
        else:
            if done:
                done(value)
        finally:
            if finally_:
                finally_()

    def test_existing_luna_settings_survive_timeline_and_regular_filter_changes(self):
        t = self.timeline
        luna = dict(type="luna", mode="preview", repairs=False, context=True)
        chain.save(self.home, "my-test", t.draft.doc["revision"], [luna])
        t.reload.click()
        self.assertIn("Luna", t.name_label.text())
        self.assertIn("OpenAI", t.description.text())
        t.add({"type":"trim"})
        with self.assertRaisesRegex(ValueError, "start"):
            t.draft.move(1, -1)
        t.commit.click()
        self.assertEqual(chain.load(self.home, "my-test")["stages"], [luna, {"type":"trim"}])

    def test_luna_consent_settings_and_lanes(self):
        t = self.timeline
        (self.home.root/"show-words").touch()
        t.luna.click()
        form = self.shell.current
        self.assertTrue(form.preview.isChecked())
        self.assertFalse(form.context.isChecked() or form.repairs.isChecked())
        form.apply.click()
        form.repairs.click()
        form.context.click()
        form.commit.click()
        self.assertIs(self.shell.current, t)
        self.assertFalse(t.down.isEnabled())
        self.assertEqual(t.chart.key, 0)
        self.assertEqual(t.chart.currentItem().data(Qt.UserRole).when, "editing")
        self.assertEqual(t.draft.steps[1], dict(type="file", name=self.script.name))
        with patch.object(t, "confirm", return_value=False) as confirm:
            t.commit.click()
            self.assertIn("OpenAI", confirm.call_args.args[1])
            self.assertIn("60 seconds", confirm.call_args.args[1])
            self.assertIn("next recording", confirm.call_args.args[1])
        self.assertFalse(chain.has_manifest(self.script.parent))
        with patch.object(t, "confirm", return_value=True):
            t.commit.click()
        stage = self.home.resolve().luna
        self.assertTrue(stage.context and stage.repairs)
        self.assertEqual(stage.mode, "apply")
        self.session.data["engine"] = "assemblyai"
        t.redraw(0)
        self.assertEqual(t.chart.currentItem().data(Qt.UserRole).when, "after")
        self.shell.back()
        self.home.select_preset("none")
        self.picker.load("my-test")
        with patch.object(self.picker, "confirm", return_value=False):
            self.picker.activate()
        self.assertIsNone(self.home.preset())

    def test_luna_trial_waits_for_a_click_and_never_changes_the_pipeline(self):
        from ...shape.luna.test_session import Model
        model = Model()
        with patch("gruve.shape.luna.session.OpenAI", return_value=model) as api:
            self.timeline.luna.click()
            self.shell.current.try_text()
            trial = self.shell.current
            trial.phrase.setPlainText("🌙 <b>red</b> folder.")
            trial.request.setPlainText("Luna fix red.")
            api.assert_not_called()
            trial.send.click()
            self.assertEqual(trial.output.toPlainText(), "🌙 <b>blue</b> folder.")
            self.assertIn("Request 93%", trial.signal.text())
            self.assertIn("Complete 98%", trial.signal.text())
            self.assertTrue(model.closed)
            trial.request.setPlainText("x" * 6001)
            self.assertFalse(trial.send.isEnabled())
            self.assertEqual(trial.output.toPlainText(), "")
            self.assertFalse(self.timeline.draft.dirty)
            self.assertFalse(chain.has_manifest(self.script.parent))

    def test_luna_trial_does_not_present_a_stale_reply(self):
        from .luna import Example
        from ...shape.luna.test_session import Model
        self.shell.open(Example, False)
        trial = self.shell.current
        jobs = []
        self.session.run = lambda task, done, **kw: jobs.append((task, done, kw["finally_"]))
        trial.send.click()
        trial.phrase.setPlainText("Something else")
        self.assertFalse(trial.send.isEnabled())
        task, done, finish = jobs.pop()
        with patch("gruve.shape.luna.session.OpenAI", return_value=Model()):
            done(task())
        finish()
        self.assertTrue(trial.send.isEnabled())
        self.assertFalse(trial.signal.text() or trial.output.toPlainText())

    def test_luna_scores_keep_near_certainty_distinct_from_endpoints(self):
        from .luna import score
        self.assertEqual([score(n) for n in (0, .001, .01, .99, .999, 1)],
                         ["0%", "<1%", "1%", "99%", ">99%", "100%"])

    def test_luna_trial_distinguishes_a_local_skip_from_a_failed_request(self):
        from .luna import Example
        from ...shape.luna.client import Unavailable
        from ...shape.luna.test_session import Model
        self.shell.open(Example, False)
        trial = self.shell.current
        model = Model()
        with patch("gruve.shape.luna.session.OpenAI", return_value=model) as api:
            trial.request.setPlainText("A beautiful day.")
            trial.send.click()
            api.assert_not_called()
            self.assertIn("Nothing was sent", trial.status.text())
            with patch.object(model, "score", side_effect=Unavailable):
                trial.request.setPlainText("Luna fix red.")
                trial.send.click()
            self.assertIn("OpenAI key", trial.status.text())
            self.assertNotIn("recording", trial.status.text())
            self.assertTrue(model.closed)

    def test_leaving_the_trial_cancels_scoring_before_the_writer(self):
        import asyncio
        import threading
        from concurrent.futures import ThreadPoolExecutor
        from .luna import Example
        from ...shape.luna.test_session import Model
        started = threading.Event()
        model = Model()

        async def score(*args):
            started.set()
            await asyncio.sleep(5)
            raise AssertionError("Scoring should have been cancelled")

        self.shell.open(Example, False)
        with patch("gruve.shape.luna.session.OpenAI", return_value=model), patch.object(model, "score", score):
            with ThreadPoolExecutor(max_workers=1) as pool:
                jobs = []
                self.session.run = lambda task, done, **kw: jobs.append(pool.submit(task))
                self.shell.current.send.click()
                self.assertTrue(started.wait(2))
                self.shell.back()
                self.assertIsNone(jobs[0].result(timeout=2))
        self.assertTrue(model.closed)
        self.assertFalse(model.writes)

    def test_luna_timing_obeys_custom_protocol_including_the_classic_alias(self):
        t = self.timeline
        t.add(dict(type="luna", mode="apply", repairs=False, context=False))
        for engine, overrides, listener in (
                ("parakeet", {}, True), ("parakeet-classic", {}, True),
                ("parakeet", {"parakeet":"jsonl"}, False),
                ("parakeet-classic", {"parakeet":"jsonl"}, False),
                ("parakeet-classic", {"parakeet":"jsonl", "parakeet-classic":"process"}, True),
                ("segments-soniox", {"segments-soniox":"jsonl"}, False),
                ("segments-soniox", {"segments-soniox":"process"}, True)):
            with self.subTest(engine=engine, overrides=overrides):
                self.shell.protocols = overrides
                self.session.data["engine"] = engine
                t.redraw(0)
                when = t.chart.currentItem().data(Qt.UserRole).when
                self.assertEqual(when, "off" if listener else "after")
                t.luna.click()
                form = self.shell.current
                self.assertIn("Unavailable" if listener else "After stop", form.timing.text())
                self.shell.back()

    def test_luna_gallery_never_inserts_a_second_step_or_bypasses_an_action(self):
        t = self.timeline
        for _ in range(2):
            t.gallery.click()
            gallery = self.shell.current
            gallery.search.setText("Luna")
            self.assertEqual(gallery.choice.stage["type"], "luna")
            self.assertTrue(gallery.add.isEnabled())
            gallery.add.click()
            form = self.shell.current
            self.assertIn("Preview is off", form.timing.text())
            form.commit.click()
            self.assertIs(self.shell.current, t)
        self.assertEqual(len(t.draft.steps), 2)
        self.assertEqual(t.chart.currentItem().data(Qt.UserRole).when, "off")
        t.remove.click()
        t.add(dict(type="preset", name="demo.action"))
        self.assertFalse(t.luna.isEnabled())
        t.gallery.click()
        gallery = self.shell.current
        gallery.search.setText("Luna")
        self.assertFalse(gallery.add.isEnabled())

    def test_gallery_search_preview_save_and_reload(self):
        t = self.timeline
        self.assertFalse(t.commit.isEnabled())
        self.assertEqual(t.edit.text(), "Edit Python")
        t.gallery.click()
        g = self.shell.current
        g.search.setText("replace")
        self.assertEqual(g.choice.stage["type"], "replace")
        QTest.keyClick(g.search, Qt.Key_Return)
        fields = self.shell.current
        self.assertFalse(fields.apply.isEnabled())
        fields.fields["find"].setPlainText("blue")
        fields.fields["replace"].setPlainText("red\n🪐")
        self.assertIn("red\n🪐", fields.result.toPlainText())
        fields.apply.click()
        self.assertTrue(t.draft.dirty)
        self.assertFalse(chain.has_manifest(self.script.parent))
        t.up.click()
        self.assertEqual(t.chart.key, 0)
        t.undo.click()
        t.redo.click()
        self.assertTrue(t.commit.isEnabled())
        t.commit.click()
        self.assertFalse(t.draft.dirty)
        self.assertEqual(self.home.stages()[0].apply("blue"), "red\n🪐")
        self.assertEqual(self.home.stages()[1], self.script)
        self.assertTrue(self.shell.grab().width() > 0)

    def test_cancel_and_conflict_leave_the_draft_open(self):
        t = self.timeline
        t.add({"type":"trim"})
        with patch.object(t, "confirm", return_value=False):
            self.shell.back()
            t.reload.click()
        self.assertIs(self.shell.current, t)
        self.assertTrue(t.draft.dirty)
        self.script.write_text("# changed by another editor\n")
        t.commit.click()
        self.assertIn("changed", self.shell.footer.text())
        self.assertTrue(t.draft.dirty)
        self.assertTrue(t.commit.isEnabled())
        self.assertFalse(chain.has_manifest(self.script.parent))
        self.assertFalse(t.compare.isHidden())
        t.compare.click()
        self.shell.current.keep_button.click()
        self.assertIs(self.shell.current, t)
        self.assertTrue(t.draft.dirty)
        t.commit.click()
        self.assertEqual(self.script.read_text(), "# changed by another editor\n")
        self.assertEqual([s.name for s in self.home.stages()], ["10-words.py", "trim"])

    def test_live_phrase_steps_and_end_action_have_the_right_phase(self):
        t = self.timeline
        self.shell.protocols["studio-mic"] = "process"
        for mode, when in (("parakeet", "after"), ("parakeet-classic", "phrase"), ("studio-mic", "phrase")):
            self.session.data.update(engine=mode)
            self.session.changed.emit(self.session.data)
            for i in (3, 4):
                self.assertEqual(t.chart.item(i).data(Qt.UserRole).when, when)
            t.add({"type":"preset", "name":"demo.action"})
            self.assertEqual(t.chart.item(4).data(Qt.UserRole).when, when)
            self.assertTrue(t.draft.terminal)
            t.drop()

    def test_edits_cannot_cross_reload_or_replace_a_newer_stage(self):
        t = self.timeline
        old = t.draft
        t.add({"type":"trim"})
        with patch.object(t, "run") as deferred, patch.object(t, "confirm", return_value=True):
            t.reset()
        self.assertTrue(t.loading)
        t.chart.setCurrentRow(3)
        t.open_step()
        t.add_filter()
        t.move_by(1)
        t.restore()
        t.drop()
        self.assertFalse(t.edit.isEnabled())
        self.assertIs(self.shell.current, t)
        self.assertEqual([s["type"] for s in t.draft.steps], ["file", "trim"])
        chain.save(self.home, "my-test", old.doc["revision"], [{"type":"upper"}])
        load = deferred.call_args
        load.args[1](load.args[0]())
        load.kwargs["finally_"]()
        t.replace(old, 0, {"type":"lower"})
        self.assertEqual(t.draft.steps, [{"type":"upper"}])
        self.assertFalse(t.draft.dirty)
        with patch.object(t, "run") as deferred:
            t.reset()
        deferred.call_args.kwargs["failed"]("Outside change")
        deferred.call_args.kwargs["finally_"]()
        self.assertEqual(t.badge.text(), "Reload failed")
        self.assertIn("Outside change", t.info.text())

    def test_all_builtins_have_a_preview_and_keep_nonbreaking_spaces(self):
        t = self.timeline
        for kind in ("trim", "spaces", "upper", "lower"):
            t.add({"type":kind})
            t.open_step()
            self.assertEqual(self.shell.current.initial, self.shell.current.sample)
            self.shell.current.apply.click()
        t.add({"type":"replace", "find":"a\u00a0b", "replace":"x"})
        fields = self.shell.current
        self.assertTrue(fields.can_leave())
        fields.fields["replace"].setPlainText("a\u00a0c")
        fields.fields["replace"].moveCursor(QTextCursor.End)
        QTest.keyClick(fields.fields["replace"], Qt.Key_Return, Qt.ShiftModifier)
        fields.sample.setPlainText("test a\u00a0b")
        self.assertEqual(fields.result.toPlainText(), "test a c\n")
        fields.apply.click()
        self.assertEqual(t.draft.steps[-1], {"type":"replace", "find":"a\u00a0b", "replace":"a\u00a0c\n"})

    def test_external_editor_refresh_and_dirty_guard(self):
        t = self.timeline
        with patch.object(self.picker, "studio") as studio:
            t.web()
            studio.assert_called_once()
            chain.save(self.home, "my-test", t.draft.doc["revision"], [{"type":"lower"}])
            t.activated(Qt.ApplicationActive)
            self.assertEqual(t.draft.steps, [{"type":"lower"}])
            t.add({"type":"trim"})
            t.web()
            studio.assert_called_once()

    def test_callback_failure_releases_the_pending_save(self):
        t = self.timeline
        t.add({"type":"trim"})
        with patch.object(t, "run") as deferred:
            t.commit.click()
        job = deferred.call_args
        self.assertTrue(t.pending)
        self.session._jobs[3] = (t, None, job.args[1], job.kwargs["finally_"], None)
        with patch.object(t, "redraw", side_effect=ValueError("Failed to redraw")):
            with self.assertRaisesRegex(ValueError, "redraw"):
                self.session._finished(3, job.args[0](), "")
        self.assertFalse(t.pending)
        self.assertTrue(t.inner.isEnabled())
        self.assertTrue(t.can_leave())
        self.assertTrue(chain.has_manifest(self.script.parent))

    def test_linked_pipeline_save_refreshes_parent(self):
        t = self.timeline
        t.add({"type":"preset", "name":"after"})
        t.commit.click()
        t.open_step()
        child = self.shell.current
        self.assertEqual(child.name, "after")
        child.add({"type":"lower"})
        child.commit.click()
        self.shell.back()
        self.assertIs(self.shell.current, t)
        t.add({"type":"trim"})
        t.commit.click()
        self.assertFalse(t.draft.dirty)
        self.assertEqual([s.name for s in self.home.stages()], ["10-words.py", "lower", "trim"])

    def test_linked_pipeline_changed_twice_in_an_external_editor_refreshes_ancestors(self):
        t = self.timeline
        t.add({"type":"preset", "name":"after"})
        t.commit.click()
        t.open_step()
        child = self.shell.current
        with patch.object(self.picker, "studio"):
            child.web()
        for stage in ({"type":"lower"}, {"type":"preset", "name":"demo.action"}):
            chain.save(self.home, "after", child.draft.doc["revision"], [stage])
            child.activated(Qt.ApplicationActive)
            self.assertEqual(child.draft.steps, [stage])
        self.shell.back()
        self.assertTrue(t.draft.terminal)
        self.assertFalse(self.picker.method.isEnabled())
        self.assertEqual(t.chart.count(), 5)

    def test_action_is_delivery_and_decline_leaves_disk_untouched(self):
        t = self.timeline
        t.add({"type":"preset", "name":"demo.action"})
        self.assertTrue(t.draft.terminal)
        self.assertEqual(t.chart.count(), 5)
        self.assertFalse(t.up.isEnabled())
        with patch.object(t, "confirm", return_value=False):
            t.commit.click()
        self.assertFalse(chain.has_manifest(self.script.parent))
        t.remove.click()
        self.assertEqual(t.chart.count(), 5)
        self.assertFalse(t.draft.dirty)
        self.assertEqual(self.home.stages(), (self.script,))

    def test_busy_listener_and_hidden_audio(self):
        t = self.timeline
        self.session.entries = [dict(clip=dict(ms=222, peaks=[8, 19]))]
        t.draw_audio()
        self.assertEqual(t.chart.peaks, [8, 19])
        (self.home.root/"hide-last-preview").touch()
        t.add({"type":"upper"})
        self.assertEqual(t.chart.peaks, [])
        self.session.data.update(engine="parakeet", state="recording")
        self.session.changed.emit(self.session.data)
        self.assertFalse(t.commit.isEnabled())
        self.session.data.update(state="error", pipeline="error")
        self.session.changed.emit(self.session.data)
        self.assertTrue(t.commit.isEnabled())

    def test_change_modes_keeps_the_order_and_draft(self):
        t = self.timeline
        t.add({"type":"prefix", "text":"hello "})  # Parameterized steps go through the editor.
        self.shell.current.apply.click()
        for engine, when in (("segments", "segments"), ("assemblyai", "after"),
                             ("streaming/soniox/stt-rt-v6", "during")):
            self.session.data.update(engine=engine)
            self.session.changed.emit(self.session.data)
            self.assertEqual(t.chart.item(1).data(Qt.UserRole).when, when)
            self.assertTrue(t.draft.dirty)
            self.assertEqual(t.chart.key, 1)
            self.assertEqual(t.draft.steps[1]["text"], "hello ")
