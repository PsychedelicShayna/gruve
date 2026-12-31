"""Run saved text without selecting a different recording plan or sending keystrokes."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import AsyncMock, patch

from .pipeline import Home
from .reprocess import inspect, process
from .test_pipeline import script


class HistoryRun(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(self.root / "profile")
        self.home.ensure()
        self.home.select_preset("cleanup-haiku")
        self.folder = self.home.presets / "other"
        self.folder.mkdir()
        self.marker = self.root / "sent"
        self.send = f"open({str(self.marker)!r}, 'w').write('sent')"
        script(self.home.inputs / "capture", self.send)
        self.home.select_input("capture")

    def steps(self, *items):
        (self.folder / ".chain.json").write_text(json.dumps(dict(version=1, stages=items)))
        return inspect(self.home, "other")

    async def test_linked_script_and_transform_stop_before_action_and_leave_defaults_alone(self):
        script(self.home.presets / "private", 'sys.stdout.write(sys.stdin.read().upper())')
        script(self.folder / "end.action", self.send)
        plan = self.steps(dict(type="preset", name="private"), dict(type="suffix", text="!"),
                          dict(type="file", name="end.action"))
        self.assertEqual(plan.held, ("other/end.action",))
        self.assertEqual([s["kind"] for s in plan.info], ["custom", "builtin"])
        self.assertEqual((await process(self.home, plan, "hey"))[0], "HEY!")
        self.assertFalse(self.marker.exists())
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(self.home.input_method(), "capture")

    async def test_command_only_is_not_a_text_processor(self):
        script(self.folder / "end.action", self.send)
        with self.assertRaisesRegex(ValueError, "text step"):
            await process(self.home, inspect(self.home, "other"), "hey")
        self.assertFalse(self.marker.exists())

    async def test_script_and_prompt_change_abort_before_running(self):
        path = script(self.folder / "step", self.send)
        for changed in (self.folder / "system-prompt.md", path.with_suffix(".md"), path):
            plan = inspect(self.home, "other")
            changed.write_text("replacement")
            with self.assertRaisesRegex(ValueError, "changed"):
                await process(self.home, plan, "hey")
        self.assertFalse(self.marker.exists())

    async def test_failure_never_copies_input_to_output_or_reveals_stderr(self):
        for body in ("sys.stderr.write(sys.stdin.read()); sys.exit(7)", "print(' ')"):
            script(self.folder / "step", body)
            script(self.folder / "zz", self.send)
            with self.assertRaises((RuntimeError, ValueError)) as problem:
                await process(self.home, inspect(self.home, "other"), "sensitive")
            self.assertNotIn("sensitive", str(problem.exception))
            self.assertFalse(self.marker.exists())

    async def test_review_names_the_real_model_and_does_not_contact_it(self):
        plan = inspect(self.home, "cleanup-haiku")
        self.assertEqual(plan.info[0]["provider"], "anthropic")
        self.assertEqual(plan.info[0]["model"], "claude-haiku-5-5")
        self.assertFalse(self.marker.exists())

    async def test_live_preview_is_not_sent_and_apply_receives_only_the_chosen_text(self):
        luna = dict(type="luna", mode="preview", repairs=True, context=True)
        plan = self.steps(luna, dict(type="upper"))
        with patch("gruve.service.reprocess._edit", new_callable=AsyncMock, return_value="other") as edit:
            self.assertEqual((await process(self.home, plan, "input"))[0], "INPUT")
            edit.assert_not_awaited()
            plan = self.steps(dict(luna, mode="apply"), dict(type="upper"))
            self.assertEqual((await process(self.home, plan, "input"))[0], "OTHER")
            edit.assert_awaited_once_with("input", plan.steps[0])

    async def test_cancel_during_external_step_terminates_it_and_releases_profile(self):
        from ..shape.filters.chain import scripts_in_use
        script(self.folder / "slow", "import time; open('started', 'w').close(); time.sleep(45)")
        task = asyncio.create_task(process(self.home, inspect(self.home, "other"), "input"))
        try:
            async with asyncio.timeout(4):
                while not (self.folder / "started").exists():
                    await asyncio.sleep(.01)
        finally:
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task
        with scripts_in_use(self.home, replacing=True):
            self.assertFalse(self.marker.exists())
