"""Contiguous speech, early work and exact scope of the optional prior excerpt."""
import asyncio
from dataclasses import replace
from pathlib import Path
import unittest
from unittest.mock import patch

from .editing import Editors
from .pipeline import Pipeline
from ..shape.filters.stages import Luna
from ..shape.luna.test_session import Model


def packet(n, text, state="text", ident="take"):
    return dict(id=ident, segment=dict(type="segment", id=n, state=state, text=text))


class EditTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.editors = Editors()
        self.plan = Pipeline("mine", (Luna("apply", False, True),), Path("input"))
        self.models = []

        def api():
            self.models.append(Model())
            return self.models[-1]

        self.enterContext(patch("gruve.shape.luna.session.OpenAI", api))
        self.addAsyncCleanup(self.editors.close)

    def begin(self, target="3", plan=None, *, streaming=False):
        editor = self.editors.begin("take", plan or self.plan, target, False, streaming=streaming)
        self.addAsyncCleanup(editor.close)
        return editor

    async def test_do_not_score_a_later_command_before_an_earlier_quotation(self):
        editor = self.begin()
        editor.update(packet(1, "unrelated", ident="other"))
        editor.update(packet(2, "A red car. Luna fix red."))
        self.assertIsNone(editor.session.task)
        self.assertEqual(editor.pending, 8)
        self.models[0].scores["quotation"] = .99
        editor.update(packet(1, "She said,"))
        await editor.session.task
        self.assertFalse(self.models[0].writes)
        self.assertEqual(self.models[0].reads[0][1]["fresh"], "She said, A red car. Luna fix red.")
        self.assertEqual(editor.pending, 0)
        editor.update(packet(1, "", "corrected"))
        self.assertEqual(editor.session.document.frame.raw, "A red car. Luna fix red.")

    async def test_streaming_partial_is_replaceable_and_final_retry_wins(self):
        editor = self.begin(streaming=True)
        editor.update(packet(1, "A red car. Luna fix red.", "pending"))
        await editor.session.task
        self.assertEqual(editor.session.document.frame.text, "A blue car.")
        editor.update(packet(1, "A read card.", "pending"))
        self.assertIsNone(editor.session.document.frame.mark)
        result = await editor.finish("A reed bed.", "3")
        self.assertEqual(result.text, "A reed bed.")
        self.assertTrue(self.models[0].closed)
        editor.update(packet(1, "stale"))
        self.assertEqual(editor.session.document.frame.raw, "A reed bed.")

    async def test_invalid_draft_never_becomes_final_speech(self):
        editor = self.begin()
        editor.update(packet(1, "A red kite. Luna fix red."))
        await editor.session.task
        editor.update(packet(20480, "bad"))
        self.assertTrue(editor.invalid)
        result = await editor.finish("Another final.", "3")
        self.assertEqual(result.text, "Another final.")
        self.assertTrue(all(api.closed for api in self.models))

    async def test_context_is_one_eligible_excerpt_and_expires(self):
        for target, plan, expected in [
            ("3", self.plan, True), ("4", self.plan, False), (None, self.plan, False),
            ("3", replace(self.plan, input_method=Path("changed")), False),
            ("3", replace(self.plan, preset="other"), False),
            ("3", replace(self.plan, stages=(Luna("apply", False, False),)), False)
        ]:
            first = self.begin()
            self.editors.remember(first, "x"*5000)
            self.assertGreater(self.editors.expiry.when() - asyncio.get_running_loop().time(), 59)
            second = self.begin(target, plan)
            self.assertEqual(second.session.context, "x"*3000 if expected else "")
            self.editors.remember(first, "a stale delivery")
            self.assertIsNone(self.editors.previous)
        third = self.begin()
        self.editors.remember(third, "x")
        self.editors.previous.expires = 0
        self.assertEqual(self.begin().session.context, "")
        self.editors.remember(self.begin(), "x")
        self.editors.begin(None, None, "", False)
        self.assertEqual(self.begin().session.context, "")

    async def test_new_target_discards_speculation_based_on_old_context(self):
        self.editors.remember(self.begin(), "The other window")
        editor = self.begin()
        editor.update(packet(1, "A red car. Luna fix red."))
        await editor.session.task
        result = await editor.finish("A red car. Luna fix red.", "4")
        self.assertEqual(result.text, "A blue car.")
        self.assertEqual([api.writes[0]["context"] for api in self.models if api.writes], ["The other window", ""])
        self.assertIsNone(editor.remembered)

    async def test_invisible_preview_makes_no_requests_and_cancellation_stops_speculation(self):
        hidden = self.begin(plan=replace(self.plan, stages=(Luna("preview", True, True),)))
        raw = "A red kite. Luna fix red."
        hidden.update(packet(1, raw))
        self.assertEqual((await hidden.finish(raw, "3")).text, raw)
        self.assertFalse(self.models[0].reads)
        editor = self.begin()
        model = self.models[-1]
        model.wait = asyncio.Event()
        editor.update(packet(1, raw))
        await asyncio.wait_for(model.writing.wait(), 1)
        await editor.close()
        self.assertTrue(model.closed)
        self.assertIsNone(editor.session)
