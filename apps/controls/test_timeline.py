"""Use real controls and the production manifest format without any running service."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPoint, QRect, Qt
    from PySide6.QtGui import QFontInfo, QTextCursor
    from PySide6.QtWidgets import QApplication
    from PySide6.QtTest import QTest
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from . import timeline_art
from .gallery import BUILT_IN, OWN, PIPELINES, SHARED
from .luna import Example
from .pipelines import Pipelines
from .session import Session
from .theme import font
from .timeline import Timeline
from .timeline_art import full
from .ui import Shell
from ...service.pipeline import Home
from ...shape.filters import chain, gallery

SIZES = (1180, 850), (1080, 828), (880, 588)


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
        self.action = self.program("demo.action", "#!/bin/sh\nexit 9\n")
        home.select_preset("my-test")
        self.session = s = Session(home, root/"run", root/"state")
        s.run = self.run_in_test
        s.data = dict(engine="segments-soniox", state="idle", queue=[])
        self.shell = shell = Shell(s)
        shell.open(Pipelines)
        self.picker = shell.current
        shell.show()
        self.addCleanup(self.close)
        # Compatibility view for step lists, also offered under Studio's document actions.
        self.picker.edit_named("my-test")
        self.timeline = shell.current
        self.assertIsInstance(self.timeline, Timeline)
        self.assertEqual(self.timeline.chart.key, 0)

    def close(self):
        with patch("gruve.apps.controls.ui.Page.confirm", return_value=True):
            self.shell.close()
        self.shell.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def program(self, name, source="#!/usr/bin/env python3\nraise RuntimeError('Never run this')\n"):
        path = self.home.presets/name
        path.write_text(source)
        path.chmod(0o700)
        return path

    def order(self, name, *stages):
        """Write a saved order from outside this window."""
        folder = self.home.presets/name
        folder.mkdir(exist_ok=True)
        chain.manifest(folder).write_text(json.dumps(dict(version=1, stages=list(stages))))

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

    def settle(self):
        for _ in range(6):
            self.app.processEvents()
            self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def resize(self, width, height):
        self.shell.screen_area = QRect(0, 0, width+20, height+32)
        self.shell.fit(self.shell.current)
        self.settle()

    def look_for(self, text):
        self.timeline.gallery.search.setText(text)
        return self.timeline.gallery.choice

    # Luna

    def test_existing_luna_settings_survive_timeline_and_regular_filter_changes(self):
        t = self.timeline
        luna = dict(type="luna", mode="preview", repairs=False, context=True)
        chain.save(self.home, "my-test", t.draft.doc["revision"], [luna])
        t.reload.click()
        self.assertEqual(t.draft.luna, luna)
        self.assertEqual([k.key for k in t.chart.tracks], ["speech", "words", "luna", "empty", "delivery"])
        t.chart.select("luna")
        self.assertTrue(t.inspector.luna.preview.isChecked() and t.inspector.luna.context.isChecked())
        self.assertIn("OpenAI", t.inspector.luna.guidance.text())
        t.add({"type":"trim"})
        with self.assertRaisesRegex(ValueError, "start"):
            t.draft.move(1, -1)
        t.commit.click()
        self.assertEqual(chain.load(self.home, "my-test")["stages"], [luna, {"type":"trim"}])

    def test_luna_consent_settings_and_lanes(self):
        t = self.timeline
        (self.home.root/"show-words").touch()
        t.chart.select("luna")
        panel = t.inspector.luna
        self.assertTrue(panel.off.isChecked())
        self.assertFalse(panel.context.isEnabled() or panel.repairs.isEnabled())
        panel.apply.click()
        self.assertFalse(panel.context.isChecked() or panel.repairs.isChecked())
        panel.repairs.click()
        panel.context.click()
        self.assertEqual(t.chart.key, "luna")
        lane = t.chart.track("luna")
        self.assertEqual((lane.when, full(lane.block), lane.wire), ("during", "Edits as you speak", "start"))
        self.assertEqual(t.draft.steps[1], dict(type="file", name=self.script.name))
        self.assertEqual(t.chart.track(1).number, 1, "Luna is a setting and has no number")
        with patch.object(t, "confirm", return_value=False) as confirm:
            t.commit.click()
            for words in ("OpenAI", "60 seconds", "next recording"):
                self.assertIn(words, confirm.call_args.args[1])
        self.assertFalse(chain.has_manifest(self.script.parent))
        with patch.object(t, "confirm", return_value=True):
            t.commit.click()
        stage = self.home.resolve().luna
        self.assertTrue(stage.context and stage.repairs)
        self.assertEqual(stage.mode, "apply")
        self.session.data["engine"] = "assemblyai"
        t.redraw("luna")
        self.assertEqual(t.chart.track("luna").when, "after")
        panel.off.click()
        t.commit.click()
        self.assertIsNone(self.home.resolve().luna)

    def test_a_preview_in_use_waits_for_its_own_consent(self):
        t = self.timeline
        t.chart.select("luna")
        t.inspector.luna.preview.click()
        self.assertEqual(full(t.chart.track("luna").block), "Waiting for your OK")
        self.assertEqual(t.chart.track("luna").when, "off")
        with patch.object(t, "confirm", return_value=True) as confirm:
            t.commit.click()
        self.assertIn("separate window", confirm.call_args.args[1])
        self.assertTrue(self.home.resolve().separate_preview)
        self.assertEqual(full(t.chart.track("luna").block), "Shows as you speak")
        self.assertFalse((self.home.root/"show-words").exists())

    def test_luna_stays_visible_while_off_and_never_reads_like_a_command(self):
        t = self.timeline
        for engine in ("segments-soniox", "assemblyai", "parakeet-classic"):
            self.session.data["engine"] = engine
            t.redraw("luna")
            lane = t.chart.track("luna")
            self.assertEqual((lane.when, lane.block, full(lane.note)), ("off", "Off", "Step 1 gets what you said"))
            item = self.look_for("luna")
            for text in (lane.spoken, lane.tip, item.spoken, item.detail, t.inspector.luna.guidance.text()):
                self.assertNotIn("Say “Luna", text)
        self.assertEqual(t.chart.track("luna").link, "Set up")
        t.add(dict(type="preset", name="demo.action"))
        self.assertEqual(t.chart.track("luna").link, "Why")

    def test_luna_trial_waits_for_a_click_and_never_changes_the_pipeline(self):
        from ...shape.luna.test_session import Model
        model = Model()
        with patch("gruve.shape.luna.session.OpenAI", return_value=model) as api:
            self.timeline.chart.select("luna")
            self.timeline.inspector.luna.trial.click()
            trial = self.shell.current
            self.assertIsInstance(trial, Example)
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
        t.set_luna(dict(type="luna", mode="apply", repairs=False, context=False))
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
                t.redraw("luna")
                self.assertEqual(t.chart.track("luna").when, "off" if listener else "after")
                self.assertIn("whole phrases" if listener else "when you stop", t.inspector.luna.guidance.text())

    def test_luna_gallery_never_inserts_a_second_step_or_bypasses_an_action(self):
        t = self.timeline
        for _ in range(2):
            self.assertEqual(self.look_for("Luna").key, ("luna",))
            self.assertTrue(t.gallery.add_button.isHidden())
            QTest.keyClick(t.gallery.search, Qt.Key_Return)
            self.assertIs(self.shell.current, t)
            self.assertEqual(t.chart.key, "luna")
            t.inspector.luna.apply.click()
        self.assertEqual([s["type"] for s in t.draft.steps], ["luna", "file"])
        t.inspector.luna.off.click()
        self.assertFalse(t.draft.dirty)
        t.add(dict(type="preset", name="demo.action"))
        t.chart.select("luna")
        self.assertFalse(t.inspector.luna.preview.isEnabled() or t.inspector.luna.apply.isEnabled())
        self.assertIn("ends in a command", t.inspector.luna.guidance.text())
        t.set_luna(dict(type="luna", mode="apply", repairs=False, context=False))
        self.assertIsNone(t.draft.luna)

    # Gallery

    def test_gallery_search_preview_save_and_reload(self):
        t = self.timeline
        self.assertFalse(t.commit.isEnabled())
        self.assertEqual(t.edit.text(), "Edit script")
        self.assertEqual(self.look_for("replace").stage["type"], "replace")
        QTest.keyClick(t.gallery.search, Qt.Key_Return)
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

    def test_gallery_tells_owned_files_from_shared_scripts_and_pipelines(self):
        t = self.timeline
        self.program("shared-words.py")
        extra = self.script.with_name("20-unused.py")
        extra.write_text(self.script.read_text())
        extra.chmod(0o700)
        (self.script.parent/"system-prompt.md").write_text("Made up.")
        self.order("my-test", dict(type="file", name=self.script.name))
        t.load()
        groups = {i.name: i for i in t.gallery.items}
        self.assertEqual({n for n, i in groups.items() if i.group == OWN}, {"10-words.py", "20-unused.py", "system-prompt.md"})
        self.assertEqual([groups[n].group for n in ("shared-words.py", "demo.action", "after", "Trim ends")],
                         [SHARED, SHARED, PIPELINES, BUILT_IN])
        self.assertEqual((groups["10-words.py"].here, groups["20-unused.py"].here), ("1", ""))
        self.assertIn("not a step", groups["20-unused.py"].spoken)
        self.assertIn("Only this pipeline owns it", groups["10-words.py"].detail)
        self.assertIn("every pipeline that uses it", groups["shared-words.py"].detail)
        self.assertIsNone(groups["system-prompt.md"].stage, "A prompt is never a step")

    def test_enter_opens_a_pipeline_and_only_add_links_it(self):
        t = self.timeline
        self.assertEqual(self.look_for("after").name, "after")
        QTest.keyClick(t.gallery.search, Qt.Key_Return)
        child = self.shell.current
        self.assertEqual((child.name, child.path()), ("after", ["my-test", "after"]))
        self.assertFalse(t.draft.dirty)
        child.open_pipeline("my-test")
        self.assertIs(self.shell.current, child, "An open pipeline does not open twice")
        self.shell.back()
        self.look_for("after")
        t.gallery.add_button.click()
        self.assertIs(self.shell.current, t)
        self.assertEqual(t.draft.steps[1], dict(type="preset", name="after"))
        t.find(adding=True)
        self.look_for("after")
        QTest.keyClick(t.gallery.search, Qt.Key_Return)
        self.assertIs(self.shell.current, t, "While adding, Enter adds")
        self.assertEqual(len(t.draft.steps), 3)

    def test_gallery_explains_what_cannot_be_linked(self):
        t = self.timeline
        self.order("after", dict(type="preset", name="my-test"))
        self.order("talks", dict(type="luna", mode="apply", repairs=False, context=False))
        self.order("lost", dict(type="preset", name="nowhere"))
        t.load()
        for name, reason in (("after", "loop"), ("talks", "Luna"), ("lost", "repair")):
            with self.subTest(name=name):
                item = next(i for i in t.gallery.items if i.name == name)
                self.assertIn(reason, item.blocked)
                self.look_for(name)
                self.assertFalse(t.gallery.add_button.isEnabled())
                self.assertTrue(t.gallery.open_button.isEnabled(), "It still opens")
        t.add(dict(type="preset", name="demo.action"))
        self.assertIn("already ends", self.look_for("demo.action").blocked)

    # Drafts and other documents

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

    def test_compare_names_a_step_that_another_program_deleted(self):
        t = self.timeline
        t.add({"type":"preset", "name":"demo.action"})
        self.action.unlink()
        with patch.object(t, "confirm", return_value=True):
            t.commit.click()
        t.compare.click()
        self.assertFalse(self.shell.current.keep_button.isEnabled())
        self.shell.back()
        self.assertTrue(t.draft.dirty)

    def test_live_phrase_steps_and_end_action_have_the_right_phase(self):
        t = self.timeline
        self.shell.protocols["studio-mic"] = "process"
        for mode, when in (("parakeet", "after"), ("parakeet-classic", "phrase"), ("studio-mic", "phrase")):
            self.session.data.update(engine=mode)
            self.session.changed.emit(self.session.data)
            self.assertEqual([t.chart.track(key).when for key in (0, "delivery")], [when, when])
            t.add({"type":"preset", "name":"demo.action"})
            self.assertEqual(t.chart.track(1).when, when)
            self.assertIsNone(t.chart.track("delivery"), "The command replaces delivery")
            self.assertTrue(t.draft.terminal)
            t.drop()

    def test_edits_cannot_cross_reload_or_replace_a_newer_stage(self):
        t = self.timeline
        old = t.draft
        t.add({"type":"trim"})
        with patch.object(t, "run") as deferred, patch.object(t, "confirm", return_value=True):
            t.reset()
        self.assertTrue(t.loading)
        t.chart.select(0)
        t.open_step()
        t.find()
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

    def test_an_unsaved_order_waits_behind_a_linked_pipeline(self):
        t = self.timeline
        t.add({"type":"preset", "name":"after"})
        t.add({"type":"trim"})
        steps = list(t.draft.steps)
        t.chart.select(1)
        t.open_step()
        child = self.shell.current
        child.add({"type":"upper"})
        child.commit.click()
        self.shell.back()
        self.assertEqual((t.draft.steps, t.draft.dirty), (steps, True))
        self.assertEqual(full(t.chart.track(1).block), "Uppercase", "It shows what the linked pipeline does now")
        self.assertTrue(t.compare.isHidden(), "A change from this window is no conflict")
        t.commit.click()
        self.assertEqual([s.name for s in self.home.stages()], ["10-words.py", "upper", "trim"])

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
        self.assertEqual([k.key for k in t.chart.tracks], ["speech", "words", "luna", 0, 1])

    def test_action_is_delivery_and_decline_leaves_disk_untouched(self):
        t = self.timeline
        t.add({"type":"preset", "name":"demo.action"})
        self.assertTrue(t.draft.terminal)
        self.assertEqual([k.key for k in t.chart.tracks], ["speech", "words", "luna", 0, 1])
        self.assertFalse(t.up.isEnabled())
        with patch.object(t, "confirm", return_value=False) as confirm:
            t.commit.click()
        self.assertIn("demo.action runs at the end", confirm.call_args.args[1])
        self.assertFalse(chain.has_manifest(self.script.parent))
        t.remove.click()
        self.assertEqual([k.key for k in t.chart.tracks], ["speech", "words", "luna", 0, "delivery"])
        self.assertFalse(t.draft.dirty)
        self.assertEqual(self.home.stages(), (self.script,))

    def test_saving_names_each_service_that_would_newly_get_the_words(self):
        t = self.timeline
        t.add({"type":"preset", "name":"cleanup-haiku"})
        with patch.object(t, "confirm", return_value=False) as confirm:
            t.commit.click()
        self.assertIn("Anthropic", confirm.call_args.args[1])
        self.assertFalse(chain.has_manifest(self.script.parent))
        with patch.object(t, "confirm", return_value=True):
            t.commit.click()
        t.add({"type":"trim"})
        with patch.object(t, "confirm") as confirm:
            t.commit.click()
            confirm.assert_not_called()  # Anthropic was approved before.
        self.assertFalse(t.draft.dirty)

    def test_a_script_page_can_save_without_touching_the_unsaved_order(self):
        t = self.timeline
        t.add({"type":"trim"})
        steps, stage = list(t.draft.steps), dict(type="file", name=self.script.name)

        def save(add=False, stage=stage, **other):
            doc = gallery.document(self.home, "my-test")
            t.script_saved(t.draft, dict(dict(stage=stage, doc=doc, changed=False), **other), add)

        def write(name, original, source):
            """What the script page does. The first write also saves the order that the folder had until now."""
            stamp = gallery.document(self.home, "my-test")["stamp"]
            gallery.save(self.home, "my-test", stamp, None, [dict(name=name, original=original, source=source)], native=True)

        source = self.script.read_text()
        write(self.script.name, source, source + "# edited\n")
        save()
        self.assertEqual((t.draft.steps, t.draft.dirty), (steps, True))
        save(stage=None)  # Only a prompt, or a file of another pipeline.
        self.assertTrue(t.compare.isHidden())
        write("20-new.py", None, source)
        save(add=True, stage=dict(type="file", name="20-new.py"))
        self.assertEqual(t.draft.steps, [*steps, dict(type="file", name="20-new.py")])
        steps, known = list(t.draft.steps), t.draft.doc["revision"]
        for problem in (dict(doc=None, changed=True), dict(changed=True)):
            with self.subTest(problem=list(problem)):
                t.compare.hide()
                save(add=True, **problem)
                self.assertFalse(t.compare.isHidden())
                self.assertEqual((t.draft.steps, t.draft.doc["revision"]), (steps, known))

    def test_a_broken_pipeline_opens_and_can_be_repaired(self):
        self.order("broken", dict(type="preset", name="nowhere"), dict(type="trim"))
        self.shell.open(Timeline, "broken", self.picker)
        t = self.shell.current
        self.assertEqual(t.badge.text(), "Needs repair")
        self.assertIn("nowhere is not in the library", t.chart.track(0).problem)
        self.assertFalse(t.apply.isEnabled())
        t.open_step()
        self.assertIs(self.shell.current, t)
        t.remove.click()
        t.commit.click()
        self.assertEqual(chain.load(self.home, "broken")["stages"], [{"type":"trim"}])
        self.assertEqual(t.badge.text(), "Saved")

    # The shared settings

    def test_busy_listener_and_hidden_audio(self):
        t = self.timeline
        self.session.entries = [dict(clip=dict(ms=222, peaks=[8, 19]))]
        self.session.results.emit(self.session.entries)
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
        for engine, when in (("segments", "segments"), ("assemblyai", "during"),
                             ("streaming/soniox/stt-rt-v6", "during")):
            self.session.data.update(engine=engine)
            self.session.changed.emit(self.session.data)
            self.assertEqual(t.chart.track("speech").when, when)
            self.assertTrue(t.draft.dirty)
            self.assertEqual(t.chart.key, 1)
            self.assertEqual(t.draft.steps[1]["text"], "hello ")

    def test_words_on_screen_changes_only_what_is_visible(self):
        t = self.timeline
        t.add({"type":"trim"})
        before = {p: p.read_bytes() for p in self.home.root.rglob("*") if p.is_file()}
        t.chart.select("words")
        t.inspector.words.show_words.click()
        self.assertTrue((self.home.root/"show-words").exists())
        self.assertEqual(t.chart.track("words").subtitle, "On")
        t.inspector.words.show_words.click()
        self.assertEqual({p: p.read_bytes() for p in self.home.root.rglob("*") if p.is_file()}, before)
        self.assertTrue(t.draft.dirty)

    def test_delivery_is_the_same_for_every_pipeline_and_waits_for_the_listener(self):
        t = self.timeline
        t.add({"type":"trim"})
        t.chart.select("delivery")
        panel, before = t.inspector.deliver, self.home.input_method()
        other = next(name for name in self.home.input_names() if name != before)
        self.assertFalse(panel.use.isEnabled())
        panel.method.setCurrentIndex(panel.method.findData(other))
        self.assertEqual(self.home.input_method(), before, "Choosing is not applying")
        self.session.data.update(engine="parakeet", state="recording")
        t.set_delivery(other)
        self.assertEqual(self.home.input_method(), before)
        self.session.data.update(engine="segments-soniox", state="idle")
        panel.check()
        panel.use.click()
        self.assertEqual(self.home.input_method(), other)
        self.assertTrue(t.draft.dirty, "The unsaved order stays")

    def test_apply_saves_first_and_a_declined_save_applies_nothing(self):
        self.shell.open(Timeline, "after", self.picker)
        t = self.shell.current
        with patch.object(self.picker, "apply_named", create=True) as switch:
            t.controls()
            self.assertEqual((t.apply.text(), t.apply.isHidden()), ("Apply", False))
            t.add({"type":"trim"})
            self.assertEqual(t.apply.text(), "Save and apply")
            with patch.object(t.draft, "save", side_effect=ValueError("Disk full")):
                t.apply_pipeline()
            switch.assert_not_called()
            t.apply_pipeline()
            switch.assert_called_once_with("after")
        self.assertEqual(chain.load(self.home, "after")["stages"], [{"type":"trim"}])
        self.assertEqual(self.home.preset(), "my-test")

    def test_run_times_belong_to_their_own_step(self):
        t = self.timeline
        self.order("after", dict(type="trim"), dict(type="upper"))
        t.load()
        t.add({"type":"preset", "name":"after"})
        t.commit.click()
        trace = [dict(name="my-test/10-words.py", ms=900, outcome="ok"), dict(name="trim", ms=60, outcome="ok"),
                 dict(name="upper", ms=40, outcome="ok")]
        self.session.entries = [dict(preset="after", trace=trace[1:]), dict(preset="my-test", trace=trace)]
        self.session.results.emit(self.session.entries)
        self.assertEqual([t.chart.track(i).time for i in (0, 1)], ["0.9 s", "0.1 s"])
        self.assertEqual(t.chart.total, "Last run 1.0 s")
        trace[0].update(outcome="failed", reason="Timed out")
        t.redraw(0)
        self.assertIn(("Last run", "Timed out. Your original words were used."), self.facts())

    def facts(self):
        grid = self.timeline.inspector.facts.grid
        rows = [[grid.itemAtPosition(r, c) for c in (0, 1)] for r in range(grid.rowCount())]
        return [(a.widget().text(), b.widget().text()) for a, b in rows if a and b and hasattr(b.widget(), "text")]

    # What is on screen

    def test_nothing_is_cut_off_or_scrolls_twice(self):
        t = self.timeline
        self.order("my-test", dict(type="file", name=self.script.name), dict(type="preset", name="cleanup-haiku"))
        for size in SIZES:
            self.resize(*size)
            t.load()
            for opened in (False, True):
                if opened:
                    t.find()
                for key in ("speech", "words", "luna", 0, 1, "delivery"):
                    with self.subTest(size=size, gallery=opened, key=key):
                        t.chart.select(key)
                        self.settle()
                        for area in (t, t.main, t.inspector.scroll):
                            self.assertLessEqual(area.widget().width(), area.viewport().width())
                        self.assertEqual(t.verticalScrollBar().maximum(), 0, "The page itself never scrolls")
                        self.assertFalse(t.chart.whole and t.chart.scroll.verticalScrollBar().isVisible())
                        for button in (t.commit, t.web_button, t.chart.divider.add, t.inspector.fold):
                            right = button.mapTo(self.shell, QPoint(button.width(), 0)).x()
                            self.assertLess(right, size[0]-15)
            t.close_gallery()

    def test_a_small_window_opens_the_gallery_on_demand(self):
        t = self.timeline
        self.resize(1080, 828)
        self.assertTrue(t.gallery.isVisible())
        self.resize(880, 588)
        self.assertFalse(t.gallery.isVisible())
        self.assertTrue(t.browse.isVisible())
        t.find()
        self.assertTrue(t.gallery.isVisible() and t.chart.isVisible())
        QTest.keyClick(t.gallery.search, Qt.Key_Escape)
        self.assertFalse(t.gallery.isVisible())
        self.assertIs(self.shell.current, t)
        t.find(adding=True)
        self.look_for("trim")
        QTest.keyClick(t.gallery.search, Qt.Key_Return)
        self.assertFalse(t.gallery.isVisible(), "It makes room again once the step is there")
        self.assertEqual(t.draft.steps[1], {"type":"trim"})

    def test_labels_have_a_short_form_before_they_are_cut(self):
        if QFontInfo(font()).family() != "Fira Sans":
            self.skipTest("The widths belong to Fira Sans")
        t = self.timeline
        self.session.data["engine"] = "segments-assemblyai"
        self.order("my-test", dict(type="preset", name="cleanup-haiku"))
        cleanup = next(iter((self.home.presets/"cleanup-haiku").glob("*.py")))
        self.order("copy", dict(type="file", name=cleanup.name))
        for source in (cleanup, cleanup.with_name("system-prompt.md")):
            target = self.home.presets/"copy"/source.name
            target.write_text(source.read_text())
            target.chmod(source.stat().st_mode)
        cut = []
        real = timeline_art.elide
        with patch.object(timeline_art, "elide", lambda metrics, text, room: cut.append(text) or real(metrics, text, room)):
            for name in ("my-test", "copy"):
                self.shell.open(Timeline, name, self.picker)
                for size in SIZES:
                    self.resize(*size)
                    for browsing in (False, True):
                        if browsing:
                            self.shell.current.find()
                        self.settle()
                        self.shell.current.chart.grab()
                    self.shell.current.close_gallery()
        self.assertEqual(cut, [])

    def test_one_wire_reaches_every_step_and_ends_in_deliver(self):
        t = self.timeline
        for steps in (0, 1, 3, 12):
            t.draft.steps = [{"type":"trim"}] * steps
            for engine in ("segments-soniox", "parakeet-classic"):
                self.session.data["engine"] = engine
                for size in SIZES:
                    with self.subTest(steps=steps, engine=engine, size=size):
                        self.resize(*size)
                        t.redraw(0 if steps else "empty")
                        self.settle()
                        for scroll in (0, 17):
                            t.chart.scroll.verticalScrollBar().setValue(scroll)
                            self.assert_unbroken(t.chart)

    def assert_unbroken(self, chart):
        first, last = chart.lanes["setting"][0], chart.lanes["end"][0]
        x = last.mapTo(chart, QPoint(chart.trunk, 0)).x()
        top = first.mapTo(chart, QPoint(0, first.height())).y()
        bottom = last.mapTo(chart, QPoint(0, last.height()//2 - 16)).y()
        image = chart.grab().toImage()
        gaps = [y for y in range(top, bottom)
                if max(image.pixelColor(x+dx, y).blue() for dx in (-1, 0, 1)) < 140]
        self.assertEqual(gaps, [])
