"""Save through the production chain and recover the same steps through the delivery API."""
import tempfile
from pathlib import Path
from unittest import TestCase

from .arrange import Draft
from ...service.pipeline import Home
from ...shape.filters import chain


class DraftTests(TestCase):
    def setUp(self):
        self.home = home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        home.ensure()
        self.preset = home.presets / "stage-test"
        self.preset.mkdir()
        self.script = self.preset / "words.py"
        self.action = home.presets / "terminal.action"
        for path in (self.script, self.action):
            path.write_text("#!/bin/sh\nexit 1\n")
            path.chmod(0o700)
        home.select_preset("stage-test")
        self.draft = Draft(chain.load(home, "stage-test"))

    def test_add_reorder_and_restore(self):
        d = self.draft
        self.assertFalse(d.dirty)
        self.assertEqual(d.add({"type": "trim"}, 0), 1)
        self.assertEqual(d.move(1, -1), 0)
        d.add({"type": "suffix", "text": "!"}, 0)
        d.replace(1, {"type": "suffix", "text": "?\n"})
        self.assertEqual(d.remove(2), 1)
        self.assertEqual(d.undo(1), 2)
        self.assertTrue(d.dirty)
        current = d.save(self.home)
        self.assertFalse(Draft(current).dirty)
        trim, suffix, script = self.home.stages()
        self.assertEqual(suffix.apply(trim.apply(" words ")), "words?\n")
        self.assertEqual(script, self.script)

    def test_luna_always_first_and_incompatible_with_actions(self):
        d = self.draft
        self.assertEqual(next(d.entries()).stage, {"type": "file", "name": "words.py"})
        step = next(e.stage for e in d.entries() if e.stage["type"] == "luna")
        self.assertEqual(step, dict(type="luna", mode="preview", repairs=False, context=False))
        self.assertEqual(d.add(step, 0), 0)
        self.assertEqual(d.luna, step)
        action = next(e.stage for e in d.entries() if e.action)
        for op in (lambda: d.add(action), lambda: d.add(step), lambda: d.move(0, 1)):
            with self.assertRaises(ValueError):
                op()
        d.remove(0)
        d.add(action)
        with self.assertRaises(ValueError):
            d.add(step)

    def test_action_always_last(self):
        d = self.draft
        terminal = next(item for item in d.entries() if item.stage.get("name") == "terminal.action")
        self.assertTrue(terminal.action)
        d.add(terminal.stage)
        self.assertEqual(d.add({"type": "lower"}, 1), 1)
        for operation in (lambda: d.add(terminal.stage), lambda: d.move(2, -1), lambda: d.move(1, 1)):
            with self.assertRaises(ValueError):
                operation()
        with self.assertRaisesRegex(ValueError, "Confirm"):
            d.save(self.home)  # This pipeline is in use, so its ending needs consent.
        self.assertEqual(self.home.stages(), (self.script,))
        d.save(self.home, allow_action=True)
        self.assertEqual(self.home.stages()[-1], self.action)

    def test_remove_all_and_redo(self):
        d = self.draft
        self.assertEqual(d.remove(0), "delivery")
        self.assertEqual(d.undo("delivery"), 0)
        self.assertFalse(d.dirty)
        self.assertEqual(d.undo(0, redo=True), "delivery")
        d.save(self.home)
        self.assertEqual(self.home.stages(), ())
        self.assertTrue(self.script.exists())

    def test_external_change_rejects_save_and_keeps_the_draft(self):
        d = self.draft
        d.add({"type": "upper"})
        self.script.write_text("#!/bin/sh\nexit 3\n")
        with self.assertRaisesRegex(ValueError, "changed"):
            d.save(self.home)
        self.assertTrue(d.dirty)
        self.assertEqual(self.home.stages(), (self.script,))
