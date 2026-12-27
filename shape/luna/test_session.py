import asyncio
import json
import unittest
from unittest.mock import patch

from .__main__ import replay
from .client import Unavailable
from .session import Session
from .policy import (AUTOMATIC, CUT, DELETION, LATER, MASK, PREVIOUS_TERM, REACTION, REPAIR, REPLY,
                     ROUTE, SCOPE, SHORT_REPLY_POLICY, TARGET, VERIFY, WORD)


class Model:
    def __init__(self, **scores):
        self.scores = scores
        self.writes = []
        self.reads = []
        self.policies = []
        self.closed = False
        self.wait = None
        self.writing = asyncio.Event()
        self.change = dict(kind="change", instruction="Luna fix red.", find="red", replace="blue")

    async def score(self, policy, data, qs):
        self.reads.append((qs, data))
        self.policies.append((qs, policy))
        if qs is ROUTE:
            answer = dict(address=.93, complete=.98, quotation=.03,
                          remove=.95 if self.change["kind"] == "remove" else .02)
        elif qs is WORD:
            answer = dict(repair=.9, verbatim=.01, deliberate=.01)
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
        elif qs is SCOPE:
            answer = dict(larger=.02, highlight=.98)
        elif qs is TARGET:
            answer = dict(different=.01, indirect=.01)
        elif qs is REACTION or qs is REPLY:
            answer = dict(accept=.01, undo=.99, extra=.01, quoted=.01)
        else:
            raise AssertionError
        overrides = self.scores.get("brief", {}) if policy == SHORT_REPLY_POLICY else {}
        return {k:overrides.get(k, self.scores.get(k, v)) for k, v in answer.items()}

    async def write(self, policy, data):
        self.writes.append(data)
        self.policies.append(("write", policy))
        self.writing.set()
        if self.wait:
            await self.wait.wait()
        if data["mode"] == "repair":
            return dict(kind="repair", instruction="", find="cloud code", replace="Claude Code")
        if data["fresh"].endswith("Undo that."):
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

    async def test_replies_see_what_changed_without_including_the_following_speech(self):
        api = Model()
        s = self.editor(api)
        head = "Other notes. " * 20
        left = head + "I opened the "
        right = " folder on the desktop."
        raw = left + "red" + right + " Luna fix red."
        s.update(raw, stable=True)
        await s.task
        self.assertEqual((await s.finish(raw + " Undo that.")).text, left + "red" + right)
        for kind in (REACTION, REPLY, TARGET):
            readings = [d for q, d in api.reads if q is kind]
            self.assertEqual(len(readings), 2 if kind is REPLY else 1)
            data = readings[0]
            self.assertEqual(readings[-1], data)
            self.assertEqual(data["original"], left[-160:] + "red" + right)
            self.assertEqual(data["revised"], left[-160:] + "blue" + right)
            self.assertFalse(data["automatic"])
            self.assertEqual(data["speech"].strip(), "Undo that.")

    async def test_agreement_can_strengthen_a_reply_but_never_override_a_veto(self):
        raw = "A red box. Luna fix red."
        for scores, restored in ((dict(undo=.65, brief=dict(undo=.94)), True),
                                 (dict(brief=dict(undo=.71)), True),
                                 (dict(brief=dict(undo=.05)), False),
                                 (dict(brief=dict(accept=.45)), False),
                                 (dict(brief=dict(quoted=.8)), False),
                                 (dict(extra=.5), False), (dict(indirect=.7), False),
                                 (dict(different=.2), False)):
            with self.subTest(scores):
                api = Model()
                s = self.editor(api)
                s.update(raw, stable=True)
                await s.task
                api.scores.update(scores)
                result = await s.finish(raw + " Undo that.")
                self.assertEqual(result.text, "A red box." if restored else "A blue box. Undo that.")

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
        self.assertIn("as spoken", result.warning)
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

    async def test_spelling_checks_protect_literals_without_asking_about_commands(self):
        raw = "I used cloud code."
        for scores, edit in ((dict(quotation=.99), True), (dict(verbatim=.7), False),
                             (dict(deliberate=.8), False), (dict(repair=.59), False)):
            with self.subTest(scores):
                api = Model(**scores)
                s = self.editor(api, repairs=True, context="Anthropic makes Claude Code.")
                result = await s.finish(raw)
                self.assertEqual(result.text, "I used Claude Code." if edit else raw)
                self.assertEqual(len(api.writes), int(edit))
                self.assertIs(api.reads[0][0], WORD)
                self.assertFalse(any(q is ROUTE for q, _ in api.reads))

    async def test_an_ambiguous_address_never_falls_through_to_spelling(self):
        api = Model(address=.1)
        s = self.editor(api, repairs=True)
        raw = "I showed Luna how to type cloud code."
        self.assertEqual((await s.finish(raw)).text, raw)
        self.assertFalse(api.writes)
        self.assertEqual([q for q, _ in api.reads], [ROUTE])

    async def test_previous_term_is_read_only_and_only_for_an_opted_in_draft(self):
        prior = "We chose blue yesterday."
        command = "Luna, change red to the color from my last dictation."
        for context in ("", prior):
            api = Model()
            api.change["instruction"] = command
            if not context:
                api.change.update(kind="wait", find="", replace="")
            s = self.editor(api, context=context)
            raw = "A red box. " + command
            result = await s.finish(raw)
            self.assertEqual(result.text, "A blue box." if context else raw)
            self.assertEqual(api.writes[0]["context"], context)
            self.assertEqual([q for q, p in api.policies if PREVIOUS_TERM in p],
                             [ROUTE, "write", VERIFY] if context else [])
        api = Model()
        api.change.update(instruction=command, find="yesterday")
        raw = "A red box. " + command
        result = await self.editor(api, context=prior).finish(raw)
        self.assertEqual(result.text, raw)

    async def test_reply_writer_knows_a_name_was_changed_automatically(self):
        api = Model()
        s = self.editor(api, repairs=True)
        s.update("I used cloud code.", stable=True)
        await s.task
        self.assertEqual(s.document.frame.text, "I used Claude Code.")
        result = await s.finish("I used cloud code. Undo that.")
        self.assertEqual(result.text, "I used cloud code.")
        self.assertNotIn("automatic", api.writes[0])
        self.assertTrue(api.writes[1]["automatic"])
        self.assertEqual([AUTOMATIC in p for q, p in api.policies if q == "write"], [False, True])

    async def test_automatic_reply_has_the_subject_after_the_name_but_no_later_speech(self):
        api = Model(repair=.9)
        raw = "The cloud code extension in my editor keeps crashing."
        s = self.editor(api, repairs=True)
        s.update(raw, stable=True)
        await s.task
        await s.finish(raw + " Undo that.")
        seen = [data for q, data in api.reads if q is TARGET]
        self.assertEqual(len(seen), 1)
        self.assertEqual(seen[0]["original"], raw)
        self.assertEqual(seen[0]["revised"], raw.replace("cloud code", "Claude Code"))
        self.assertEqual(seen[0]["speech"], "Undo that.")

    async def test_unnamed_followup_starts_word_check_in_parallel_with_reply(self):
        api = Model()
        raw = "A red box. Luna fix red."
        s = self.editor(api, repairs=True)
        s.update(raw, stable=True)
        await s.task
        started = asyncio.Event()
        score = api.score

        async def concurrent(policy, data, questions):
            if questions is WORD:
                started.set()
                raise Unavailable
            if questions is ROUTE:
                await asyncio.wait_for(started.wait(), .5)
            return await score(policy, data, questions)

        api.score = concurrent
        result = await s.finish(raw + " Undo that.")
        self.assertTrue(started.is_set())
        self.assertEqual(result.text, "A red box.")
        self.assertIsNone(result.warning)

    async def test_speculative_spelling_failure_is_reported_if_it_is_needed(self):
        api = Model()
        raw = "A red box. Luna fix red."
        s = self.editor(api, repairs=True)
        s.update(raw, stable=True)
        await s.task
        api.scores.update(address=.01, undo=.01)
        score = api.score

        async def unavailable(policy, data, questions):
            if questions is WORD:
                raise Unavailable
            return await score(policy, data, questions)

        api.score = unavailable
        result = await s.finish(raw + " We met at noon.")
        self.assertIn("unavailable", result.warning)
        self.assertEqual(result.text, "A blue box. We met at noon.")

    async def test_a_slow_speculative_spelling_question_cannot_delay_a_clear_reply(self):
        api = Model()
        raw = "A red box. Luna fix red."
        s = self.editor(api, repairs=True)
        s.update(raw, stable=True)
        await s.task
        cancelled = asyncio.Event()
        score = api.score

        async def slow(policy, data, questions):
            if questions is WORD:
                try:
                    await asyncio.Event().wait()
                finally:
                    cancelled.set()
            return await score(policy, data, questions)

        api.score = slow
        result = await s.finish(raw + " Undo that.", timeout=.8)
        self.assertTrue(cancelled.is_set())
        self.assertEqual(result.text, "A red box.")
        self.assertIsNone(result.warning)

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

    async def test_a_page_in_the_pipe_is_not_a_displayed_edit(self):
        raw = "A red box. Luna fix red."
        later = raw + " Undo that."
        for shown in ("", later, raw):
            api = Model()
            s = self.editor(api, displayed=lambda frame: shown if frame.mark else "")
            s.update(raw, stable=True)
            await s.task
            self.assertEqual((await s.finish(later)).text,
                             "A red box." if shown == raw else "A blue box. Undo that.")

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

    async def test_finish_retries_a_failed_live_read_once_on_the_same_words(self):
        text = "It was red. Luna fix red."
        for recover in (True, False):
            with self.subTest(recover=recover):
                api = Model()
                calls = []
                score = api.score

                async def interrupted(policy, data, questions):
                    if questions is VERIFY:
                        calls.append(data["before"])
                        if not recover or len(calls) == 1:
                            raise Unavailable
                    return await score(policy, data, questions)

                api.score = interrupted
                s = self.editor(api)
                s.update(text, stable=True)
                await s.task
                self.assertEqual(len(calls), 1)
                result = await s.finish(text)
                self.assertEqual(len(calls), 2)
                self.assertEqual(result.text, "It was blue." if recover else text)
                self.assertEqual(bool(result.warning), not recover)

    async def test_finish_retries_the_latest_snapshot_skipped_during_backoff(self):
        api = Model()
        score = api.score

        async def down(*args):
            raise Unavailable

        api.score = down
        s = self.editor(api)
        s.update("A red balloon. Luna fix red.", stable=True)
        await s.task
        api.score = score
        s.retry_at = asyncio.get_running_loop().time() + 60
        text = "A red kite. Luna fix red."
        s.update(text, stable=True)
        await s.task
        self.assertFalse(api.writes)
        result = await s.finish(text)
        self.assertEqual(result.text, "A blue kite.")
        self.assertIsNone(result.warning)
        self.assertEqual([item["fresh"] for item in api.writes], [text])

    async def test_finish_never_retries_a_declined_edit_or_a_superseded_snapshot(self):
        for first_unavailable in (False, True):
            with self.subTest(first_unavailable=first_unavailable):
                api = Model(address=.01)
                score = api.score
                seen = []

                async def check(policy, data, questions):
                    seen.append(data["fresh"])
                    if first_unavailable:
                        raise Unavailable
                    return await score(policy, data, questions)

                api.score = check
                s = self.editor(api)
                text = "A red kite. Luna fix red."
                s.update(text, stable=True)
                await s.task
                final = "A red kite." if first_unavailable else text
                self.assertEqual((await s.finish(final)).text, final)
                self.assertEqual(seen, [text])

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

    async def test_replay_deadline_includes_the_final_writer(self):
        api = Model()
        api.wait = asyncio.Event()
        outputs = []
        text = "A red kite. Luna fix red."
        async with asyncio.timeout(1):
            rc = await replay([text], api=api, emit=outputs.append, timeout=.02)
        final = json.loads(outputs[-1])
        self.assertEqual((rc, final["result"]), (1, text))
        self.assertIn("timed out", final["warning"])
        self.assertTrue(api.closed)

    async def test_a_complete_but_ambiguous_deletion_still_cannot_remove_the_mark(self):
        for target, scores, expected in (
                ("blue", dict(dismiss=.6), "A blue kite. Luna delete yellow."),
                ("blue", dict(word=.1), "A blue kite. Luna delete yellow."),
                ("kite", {}, "A blue kite. Luna delete yellow."),
                ("kite", dict(dismiss=.6), "A blue.")):
            with self.subTest(target=target, scores=scores):
                api = Model()
                s = self.editor(api)
                raw = "A red kite. Luna fix red."
                s.update(raw, stable=True)
                await s.task
                instruction = "Luna delete kite." if expected == "A blue." else "Luna delete yellow."
                api.change = dict(kind="remove", instruction=instruction, find=target, replace="")
                api.scores.update(address=.99, complete=.98, undo=.02, remove=.99, **scores)
                self.assertEqual((await s.finish(raw+" "+instruction)).text, expected)

    async def test_removal_disguised_as_replacement_still_needs_both_guards(self):
        for new in ("the kite", "it"):
            for scores in (dict(remove=.2, direct=.85), dict(remove=.96, direct=.85)):
                api = Model(**scores)
                api.change.update(find="the red kite", replace=new)
                raw = "I had the red kite. Luna fix red."
                self.assertEqual((await self.editor(api).finish(raw)).text, raw)

    async def test_words_spoken_before_preview_do_not_answer_it(self):
        api = Model()
        api.wait = asyncio.Event()
        s = self.editor(api)
        raw = "It was red. Luna fix red."
        s.update(raw, stable=True)
        await asyncio.wait_for(api.writing.wait(), 1)
        s.update(raw+" Undo that.", stable=True)
        api.wait.set()
        result = await s.finish(raw+" Undo that.")
        self.assertEqual(result.text, "It was blue. Undo that.")
        self.assertFalse(any(q is REACTION for q, _ in api.reads))

    async def test_later_evidence_reaches_all_edits_in_a_single_snapshot(self):
        for veto in ("withdrawn", "reported"):
            api = Model()
            original = api.score

            async def score(policy, data, qs):
                result = await original(policy, data, qs)
                if qs is LATER and data["edit"]["find"] == "red":
                    result[veto] = 1.
                return result

            async def write(policy, data):
                if "Luna fix red." in data["fresh"]:
                    return api.change
                if "Luna fix long." in data["fresh"]:
                    return dict(kind="change", instruction="Luna fix long.", find="long", replace="short")
                return {}

            api.score, api.write = score, write
            s = self.editor(api)
            raw = "A red car. Luna fix red. A long line. Luna fix long."
            s.update(raw, stable=True)
            await s.task
            self.assertEqual(s.document.frame.text, "A blue car. A short line.")
            tail = " I take back the color change." if veto == "withdrawn" else " End quote."
            self.assertEqual((await s.finish(raw+tail)).text, raw+tail)
            checks = [d["continuation"] for q,d in api.reads if q is LATER]
            self.assertEqual(len(checks), 2)
            self.assertTrue(all(t.endswith(tail.strip()) and "fix long" not in t for t in checks))

    async def test_check_sees_a_complete_split_quote_or_withdrawal(self):
        for lead, end in (("End quo", "te."), ("I take back the color cha", "nge.")):
            api = Model()
            s = self.editor(api)
            raw = "A red car. Luna fix red. " + lead
            s.update(raw, stable=True)
            await s.task
            api.scores["reported"] = .99
            self.assertEqual((await s.finish(raw+end)).text, raw+end)
            self.assertEqual([d["continuation"] for q,d in api.reads if q is LATER], [lead+end])

    async def test_article_change_does_not_bypass_a_failed_deletion_assessment(self):
        for score in (.98, .1):
            with self.subTest(score):
                await self.guard_article_change(score)

    async def guard_article_change(self, score):
        api = Model()
        api.change.update(replace="yellow")
        s = self.editor(api)
        raw = "A red apple. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        api.change.update(instruction="Luna delete yellow.", find="A yellow apple", replace="An apple")
        api.scores.update(remove=score, dismiss=.6, complete=.98, undo=.02)
        result = await s.finish(raw+" Luna delete yellow.")
        self.assertEqual(result.text, "A yellow apple. Luna delete yellow.")
        self.assertTrue(any(q is SCOPE for q,_ in api.reads))

    async def test_a_larger_explicit_deletion_can_include_the_mark(self):
        api = Model()
        s = self.editor(api)
        raw = "We walked. A red car. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        api.change = dict(kind="remove", instruction="Luna delete the last sentence.", find="A blue car.", replace="")
        api.scores.update(remove=.98, dismiss=.6, larger=.99, highlight=.02, complete=.98, undo=.02)
        result = await s.finish(raw+" Luna delete the last sentence.")
        self.assertEqual(result.text, "We walked.")

    async def test_short_substitution_requires_high_agreement_but_no_deletion_request(self):
        api = Model(remove=.01)
        api.change = dict(kind="change", instruction="Luna abbreviate the city.", find="New York City", replace="NYC")
        result = await self.editor(api).finish("I live in New York City. Luna abbreviate the city.")
        self.assertEqual(result.text, "I live in NYC.")

    async def test_cancel_while_rechecking(self):
        api = Model()
        original = api.score
        rechecking = asyncio.Event()

        async def score(policy, data, qs):
            if qs is LATER:
                rechecking.set()
                await asyncio.Event().wait()
            return await original(policy, data, qs)

        api.score = score
        s = self.editor(api)
        raw = "A red kite. Luna fix red."
        s.update(raw, stable=True)
        await s.task
        task = asyncio.create_task(s.finish(raw+" Next."))
        await asyncio.wait_for(rechecking.wait(), 1)
        n = len(self.views)
        await s.close()
        with self.assertRaises(asyncio.CancelledError):
            await task
        self.assertTrue(api.closed)
        self.assertEqual(len(self.views), n)

    async def test_writer_failure_or_edit_limit_preserves_checked_prefix(self):
        for limit in (1, 32):
            api = Model()
            s = self.editor(api)
            raw = "A red kite. Luna fix red."
            s.update(raw, stable=True)
            await s.task

            async def broken(*args):
                raise Unavailable

            api.write = broken
            with patch("gruve.shape.luna.session.MAX_EDITS", limit):
                result = await s.finish(raw + " Luna add a bird.")
            self.assertEqual(result.text, "A blue kite. Luna add a bird.")
            self.assertTrue(result.warning)
