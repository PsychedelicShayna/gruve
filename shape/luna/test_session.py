import asyncio
import unittest

from .client import Unavailable
from .session import Session
from .policy import CUT, DELETION, LATER, MASK, REACTION, REPAIR, REPLY, ROUTE, VERIFY


class Model:
    def __init__(self, **scores):
        self.scores = scores
        self.writes = []
        self.reads = []
        self.closed = False
        self.wait = None
        self.writing = asyncio.Event()
        self.change = dict(kind="change", instruction="Luna fix red.", find="red", replace="blue")

    async def score(self, policy, data, qs):
        self.reads.append((qs, data))
        if qs is ROUTE:
            answer = dict(address=.93, complete=.98, quotation=.03,
                          remove=.95 if self.change["kind"] == "remove" else .02, repair=.9)
        elif qs is MASK:
            answer = dict(missing=.01, reported=.04)
        elif qs is REPAIR:
            answer = dict(better=.95 if "Claude Code" in data["A"] else .01, deliberate=.01)
        elif qs is VERIFY:
            answer = dict(direct=.98, faithful=.99, bounded=.99, retain=.01, uncertain=.06)
        elif qs is LATER:
            answer = dict(reported=.02, withdrawn=.02)
        elif qs is CUT:
            answer = dict(word=.99, only=.99, other=.01)
        elif qs is DELETION:
            answer = dict(remove=.99, dismiss=.01)
        elif qs is REACTION or qs is REPLY:
            answer = dict(accept=.01, undo=.99, extra=.01, quoted=.01)
        else:
            raise AssertionError
        return {k:self.scores.get(k, v) for k, v in answer.items()}

    async def write(self, policy, data):
        self.writes.append(data)
        self.writing.set()
        if self.wait:
            await self.wait.wait()
        if data["mode"] == "repair":
            return dict(kind="repair", instruction="", find="cloud code", replace="Claude Code")
        if data["fresh"].strip() == "Undo that.":
            return dict(kind="undo", instruction="Undo that.", find="", replace="")
        if self.change["instruction"] in data["fresh"]:
            return self.change
        return {}

    async def close(self):
        self.closed = True


class Sessions(unittest.IsolatedAsyncioTestCase):
    def editor(self, api, **options):
        self.views = []
        s = Session(lambda frame, reading:self.views.append((frame, reading)), api=api, **options)
        self.addAsyncCleanup(s.close)
        return s

    async def test_no_name_no_requests_without_passive_or_mark(self):
        api = Model()
        result = await self.editor(api).finish("We should delete yellow.")
        self.assertEqual(result.text, "We should delete yellow.")
        self.assertFalse(api.reads)
        self.assertTrue(api.closed)

    async def test_streamed_draft_ready_before_stop_and_undoable(self):
        api = Model()
        s = self.editor(api)
        raw = "It was red. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        frame, reading = self.views[-1]
        self.assertEqual((frame.text, frame.mark.before, frame.mark.after), ("It was blue.", "red", "blue"))
        self.assertEqual((reading.score, reading.complete), (.93, .98))
        self.assertEqual((await s.finish(raw + " Undo that.")).text, "It was red.")
        self.assertIsNone(self.views[-1][0].mark)
        self.assertTrue(api.closed)

    async def test_late_quote_reverts_verified_edit(self):
        api = Model()
        s = self.editor(api)
        raw = "It was red. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        self.assertEqual(s.document.frame.text, "It was blue.")
        api.scores["reported"] = .91
        raw += " End quote."
        result = await s.finish(raw)
        self.assertEqual(result.text, raw)
        self.assertIn("original", result.warning)
        self.assertEqual(self.views[-1][0].text, raw)

    async def test_an_append_cannot_starve_the_live_preview(self):
        api = Model()
        api.wait = asyncio.Event()
        s = self.editor(api)
        raw = "It was red. Luna fix red."
        s.update(raw, stable=True)
        await asyncio.wait_for(api.writing.wait(), 1)
        s.update(raw + " The", stable=True)
        s.update(raw + " The next sentence.", stable=True)
        api.wait.set()
        await s.task
        self.assertEqual(s.document.frame.text, "It was blue. The next sentence.")
        result = await s.finish(s.document.frame.raw)
        self.assertEqual(result.text, "It was blue. The next sentence.")
        self.assertEqual(len([q for q, _ in api.reads if q is LATER]), 1)

    async def test_rewrite_during_request_suppresses_stale_edit(self):
        api = Model()
        api.wait = asyncio.Event()
        s = self.editor(api)
        s.update("It was red. Luna fix red.", stable=True)
        await asyncio.wait_for(api.writing.wait(), 1)
        s.update("It was read by Lou.", stable=True)
        api.wait.set()
        self.assertEqual((await s.finish("It was read by Lou.")).text, "It was read by Lou.")
        self.assertFalse(any(f.mark for f, _ in self.views))

    async def test_debounce_and_final_do_not_process_intermediate_partials(self):
        api = Model()
        s = self.editor(api)
        for raw in ("Luna", "Luna fix", "It was red. Luna fix red."):
            s.update(raw)
        self.assertEqual((await s.finish(raw)).text, "It was blue.")
        self.assertEqual(len(api.writes), 1)
        self.assertEqual(len(api.reads), 3)
        self.assertNotIn("Luna fix red.", next(data for q, data in api.reads if q is MASK)["before"])

    async def test_reassess_incomplete_request_on_new_context(self):
        api = Model(complete=.21)
        s = self.editor(api)
        s.update("It was red. Luna fix", stable=True)
        await s.task
        self.assertFalse(api.writes)
        self.assertEqual(self.views[-1][1].complete, .21)
        api.scores["complete"] = .91
        self.assertEqual((await s.finish("It was red. Luna fix red.")).text, "It was blue.")

    async def test_numeric_vetoes_and_higher_bar_for_deletion(self):
        raw = "It was red. Luna fix red."
        for scores in (dict(address=.4), dict(quotation=.7), dict(complete=.4), dict(uncertain=.77),
                       dict(missing=.9), dict(bounded=.42), dict(faithful=.56), dict(retain=.9)):
            with self.subTest(scores):
                self.assertEqual((await self.editor(Model(**scores)).finish(raw)).text, raw)
        for scores in (dict(direct=.83), dict(remove=.87)):
            api = Model(**scores)
            api.change.update(kind="remove", replace="")
            self.assertEqual((await self.editor(api).finish(raw)).text, raw)

    async def test_passive_repairs_require_agreement_in_both_orders(self):
        raw = "I used cloud code."
        for scores, expected in (({}, "I used Claude Code."), (dict(better=.99), raw), (dict(deliberate=.2), raw)):
            api = Model(address=.09, **scores)
            s = self.editor(api, repairs=True, context="x"*4000)
            self.assertEqual((await s.finish(raw)).text, expected)
            self.assertEqual(len([q for q, _ in api.reads if q is REPAIR]), 2)
            self.assertEqual(len(api.writes[0]["context"]), 3000)

    async def test_timeout_or_failure_keeps_original(self):
        api = Model()
        api.wait = asyncio.Event()
        text = "A red balloon. Luna fix red."
        result = await self.editor(api).finish(text, timeout=.02)
        self.assertEqual(result.text, text)
        self.assertIn("timed out", result.warning)
        self.assertTrue(api.closed)

    async def test_clarification_can_resolve_a_mark_but_repetition_alone_cannot(self):
        for overrides in (dict(), dict(word=.72), dict(other=.4), dict(dismiss=.6)):
            api = Model()
            s = self.editor(api)
            raw = "It was red today. Luna fix red."
            s.update(raw, stable=True)
            await s.task
            api.scores.update(address=.36, complete=.03, undo=.03)
            s.update(raw+" Delete yellow.", stable=True)
            await s.task
            self.assertEqual(len(api.writes), 1)
            clarification = "Delete yellow. Yo Luna, delete the actual word."
            api.change = dict(kind="remove", instruction=clarification, find="blue", replace="")
            api.scores.update(address=.99, remove=.99, **overrides)
            result = await s.finish(raw+" "+clarification)
            expected = "It was blue today. "+clarification if overrides else "It was today."
            self.assertEqual(result.text, expected)
            # The displayed scores come from the original predicates, even
            # when independent evidence changes the decision to edit.
            self.assertTrue(any(r.score == .99 and r.complete == .03 for _, r in self.views))

    async def test_no_unnamed_feedback_when_preview_is_off(self):
        api = Model()
        s = self.editor(api, visible=False)
        raw = "A red box. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        self.assertEqual((await s.finish(raw+" Undo that.")).text, "A blue box. Undo that.")
        self.assertEqual(len(api.writes), 1)

    async def test_provider_failure(self):
        text = "A red balloon. Luna fix red."
        async def unavailable(*args):
            raise Unavailable

        api = Model()
        api.score = unavailable
        result = await self.editor(api).finish(text)
        self.assertEqual(result.text, text)
        self.assertIn("unavailable", result.warning)
        self.assertTrue(api.closed)

    async def test_unavailable_overlay_does_not_interrupt_processing(self):
        def broken(*args):
            raise OSError

        s = Session(broken, api=Model())
        self.assertEqual((await s.finish("It was red. Luna fix red.")).text, "It was blue.")

    async def test_cancel_aborts_writer_without_any_output(self):
        api = Model()
        api.wait = asyncio.Event()
        s = self.editor(api)
        s.update("It was red. Luna fix red.", stable=True)
        await asyncio.wait_for(api.writing.wait(), 1)
        await s.close()
        self.assertTrue(s.task.cancelled() and api.closed)
        self.assertFalse(any(f.mark for f, _ in self.views))
