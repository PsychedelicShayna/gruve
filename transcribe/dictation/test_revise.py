import asyncio
import unittest
from unittest.mock import AsyncMock, patch

from .compose import Draft
from .revise import Decisions


def draft(first, second, overlap=False):
    events = []
    text = Draft(events.append)
    for number, words in enumerate([first, second], 1):
        start = (number - 1) * (80000 if overlap else 118400)
        text.heard({"type": "segment", "id": number, "state": "pending", "text": "",
                    "from": start, "to": start + 118400})
        text.answer(number, words)
    return Decisions(text), events


class Revisions(unittest.IsolatedAsyncioTestCase):
    async def test_join_only_on_known_unmatched_audio_overlap(self):
        for overlap in [True, False]:
            decision, events = draft("we saw the yellow firms today", "the yellow ferns today again", overlap)
            decision.ask = AsyncMock(return_value=[0.99, 0.05, 0.10])
            await decision.review(2)
            self.assertEqual(decision.draft.parts[1], "we saw" if overlap else "we saw the yellow firms today")
            self.assertEqual(events[-1]["state"], "corrected" if overlap else "text")

    async def test_a_context_change_and_the_specific_replacement_must_both_be_likely(self):
        for scores in (None, [], [0, 0.4, 1], [0, 1, 0.4], [0, float("nan"), 1], [0, 0.92, 0.97]):
            decision, _ = draft("Water the firms.", "Those ferns by the door.")
            decision.ask = AsyncMock(return_value=scores)
            await decision.review(2)
            self.assertEqual(decision.draft.parts[1],
                             "Water the ferns." if scores == [0, 0.92, 0.97] else "Water the firms.")
            self.assertEqual(decision.draft.parts[2], "Those ferns by the door.")

    async def test_late_and_slow_answers_never_replace_text(self):
        decision, _ = draft("Water the firms", "Those ferns")
        async def stale(pair):
            decision.draft.parts[2] = "Different words"
            return [0, 1, 1]
        decision.ask = stale
        await decision.review(2)
        self.assertEqual(decision.draft.parts[1], "Water the firms")
        blocked = asyncio.Event()
        with patch.object(decision, "run", blocked.wait):
            decision.heard(2)
            await asyncio.sleep(0)
            await asyncio.wait_for(decision.close(), 0.1)
        self.assertTrue(decision.task.cancelled())
        self.assertEqual(decision.draft.transcript(), "Water the firms Different words")

    async def test_no_model_request_without_an_actionable_proposal(self):
        decision, _ = draft("One two three.", "A new day.")
        decision.ask = AsyncMock(return_value=[1, 1, 1])
        await decision.review(2)
        decision.ask.assert_not_called()

    async def test_close_reaps_a_stalled_judge_after_a_real_reply(self):
        import sys
        from . import revise

        decision, events = draft("Water the firms.", "Those ferns by the door.")
        launch = asyncio.create_subprocess_exec

        async def helper(program, **kwargs):
            self.assertEqual(program, revise.JUDGE)
            return await launch(sys.executable, "-c",
                                "import sys, time; input(); print('[0,1,1]', flush=True); time.sleep(30)",
                                **kwargs)

        with patch.object(asyncio, "create_subprocess_exec", helper):
            try:
                decision.heard(2)
                async with asyncio.timeout(3):
                    while events[-1]["state"] != "corrected":
                        await asyncio.sleep(0.01)
                decision.draft.parts[2] = "Those firms across the road."
                decision.heard(2)
                await asyncio.sleep(0)
            finally:
                await asyncio.wait_for(decision.close(), 1)
        self.assertIsNotNone(decision.process.returncode)
        self.assertEqual(decision.draft.transcript(), "Water the ferns. Those firms across the road.")

    async def test_rank_only_usable_words_and_keep_mid_sentence_case(self):
        for earlier, later in [
            ("That's why we water the firms.", "That way the ferns grow."),
            ("That is why we water the firms.", "That's how the ferns grow."),
            ("These tests water the firms.", "Ferns grow in this test."),
        ]:
            decision, _ = draft(earlier, later)
            decision.ask = AsyncMock(return_value=[0, 1, 1])
            await decision.review(2)
            self.assertEqual(decision.draft.parts[1], earlier.replace("firms", "ferns"))

    async def test_changed_support_restores_the_original_before_or_after_a_decision(self):
        for before in (True, False):
            decision, events = draft("I photographed the plain.", "Look at the plane")
            text = decision.draft

            def third():
                text.heard({"type": "segment", "id": 3, "state": "pending", "text": "",
                            "from": 198400, "to": 316800})
                text.answer(3, "Look at the planet Mars.")

            async def reply(pair):
                if before:
                    third()
                return [0, 1, 1]

            decision.ask = reply
            await decision.review(2)
            if not before:
                self.assertEqual(text.parts[1], "I photographed the plane.")
                third()
                changes = [e["text"] for e in events if e["state"] == "corrected" and e["id"] == 1]
                self.assertEqual(changes, ["I photographed the plane.", "I photographed the plain."])
            self.assertEqual(text.transcript(), "I photographed the plain. Look at the planet Mars.")

    async def test_join_cannot_hide_a_changed_quantity(self):
        left = "We paid 1.50 for yellow firms today"
        right = "We paid 150 for yellow ferns today"
        decision, _ = draft(left, right, overlap=True)
        decision.ask = AsyncMock(return_value=[1, 0, 0])
        await decision.review(2)
        self.assertEqual(decision.draft.transcript(), left + " " + right)

    async def test_join_preserves_unit_case(self):
        left = "We measured 10 mW at the input today"
        right = "We measured 10 MW at the inlet today"
        decision, _ = draft(left, right, overlap=True)
        decision.ask = AsyncMock(return_value=[1, 0, 0])
        await decision.review(2)
        self.assertEqual(decision.draft.transcript(), left + " " + right)

    async def test_join_survives_an_unrelated_tail_trim_and_adjacent_edit(self):
        for before in (True, False):
            for padding in ("", "word " * 25):
                decision, _ = draft("We saw the yellow firms today",
                                    "the yellow ferns today " + padding + "beside the plain by the door", True)
                text = decision.draft
                def third():
                    text.heard({"type": "segment", "id": 3, "state": "pending", "text": "",
                                "from": 160000, "to": 278400})
                    text.answer(3, "by the door of the plane.")
                async def reply(pair):
                    if before:
                        third()
                    return [1, 0, 0]
                decision.ask = reply
                await decision.review(2)
                if not before:
                    third()
                self.assertEqual(text.parts[1], "We saw")
                decision.ask = AsyncMock(return_value=[0, 1, 1])
                await decision.review(3)
                self.assertEqual(text.parts[1], "We saw")
                self.assertTrue(text.parts[2].endswith("beside the plane"))

    async def test_context_correction_survives_a_trim_beyond_the_excerpt(self):
        for before in (True, False):
            decision, _ = draft("Water the firms.", "Those ferns " + "grow " * 24 + "by the door")
            text = decision.draft
            def third():
                text.heard({"type": "segment", "id": 3, "state": "pending", "text": "",
                            "from": 198400, "to": 316800})
                text.answer(3, "by the door of the house.")
            async def reply(pair):
                if before:
                    third()
                return [0, 1, 1]
            decision.ask = reply
            await decision.review(2)
            if not before:
                third()
            self.assertEqual(text.parts[1], "Water the ferns.")
            self.assertTrue(text.parts[2].endswith("grow"))

    async def test_one_new_sentence_capital_does_not_mask_an_overlap(self):
        decision, _ = draft("We saw the yellow firms today", "The yellow ferns today again", True)
        decision.ask = AsyncMock(return_value=[1, 0, 0])
        await decision.review(2)
        self.assertEqual(decision.draft.parts[1], "We saw")
        self.assertEqual(decision.draft.parts[2], "The yellow ferns today again")

    async def test_spoken_numbers_and_units_are_not_spelling_suggestions(self):
        for left, right in [
            ("It costs ten million dollars", "Ten billion dollars total"),
            ("It costs thirteen dollars", "thirty dollars total"),
            ("Use 10 meters here", "10 liters here instead"),
        ]:
            for overlap in (True, False):
                decision, _ = draft(left, right, overlap)
                decision.ask = AsyncMock(return_value=[1, 1, 1])
                await decision.review(2)
                self.assertEqual(decision.draft.transcript(), left + " " + right)
                decision.ask.assert_not_called()

    async def test_unit_at_start_of_second_clip_remains_case_sensitive(self):
        left = "Use 10 mg at the input today"
        right = "Mg at the inlet today"
        decision, _ = draft(left, right, True)
        decision.ask = AsyncMock(return_value=[1, 0, 0])
        await decision.review(2)
        self.assertEqual(decision.draft.transcript(), left + " " + right)

    async def test_later_names_places_and_spelled_letters_supply_the_candidate(self):
        for left, right, expected in [
            ("Send the file to Shaun.", "Sean spells it S E A N.", "Send the file to Sean."),
            ("His name is John.", "Jon spells it J O N.", "His name is Jon."),
            ("Ask Mark.", "He spells it M A R C.", "Ask Marc."),
            ("Ask Mark.", "He spells it M-A-R-C.", "Ask Marc."),
            ("We landed in leads.", "Leeds is in Yorkshire.", "We landed in Leeds."),
            ("Meet me in read ing.", "Reading is in Berkshire.", "Meet me in Reading."),
            ("The get repository.", "Git shows no changes.", "The Git repository."),
        ]:
            with self.subTest(left=left, right=right):
                decision, _ = draft(left, right)
                decision.ask = AsyncMock(return_value=[0, 1, 1])
                await decision.review(2)
                self.assertEqual(decision.draft.parts[1], expected)
                self.assertEqual(decision.draft.parts[2], right)

    async def test_no_number_or_sentence_boundary_absorbed_by_a_spelling(self):
        from .revise import alternative_word
        for left, right in [
            ("Take room one.", "Roomone."),
            ("Read. Ing.", "Reading."),
            ("Take 10 meters.", "Liters."),
            ("Ask Mark.", "M A R C."),
        ]:
            self.assertIsNone(alternative_word(left.split(), right.split()))

    async def test_proposals_preserve_grammar_and_use_evidence_for_capitals(self):
        from .revise import alternative_word
        for earlier, later, expected in [
            ("Meet Alan in Paris.", "Alain spells it A L A I N.", "Meet Alain in Paris."),
            ("On the way to cans.", "Cannes hosts a festival.", "On the way to Cannes."),
            ("I want to right a letter.", "Write it by hand.", "I want to write a letter."),
            ("The son was setting.", "Sun sets at nine today.", "The sun was setting."),
            ("We need to site the paper.", "That is spelled C I T E.", "We need to cite the paper."),
            ("Ask mark.", "Marc spells it M A R C.", "Ask Marc."),
            ("Call Mark.", "He spelt it M, A, R, C.", "Call Marc."),
            ("Call Mark.", "He spells it M.A.R.C.", "Call Marc."),
            ("Call Mark.", "He spells it M A R C I think.", "Call Marc."),
        ]:
            with self.subTest(earlier=earlier, later=later):
                self.assertEqual(alternative_word(earlier.split(), later.split()), expected.split())
        self.assertIsNone(alternative_word("Ask if Dan is coming.".split(), "Denis said yes.".split()))

    async def test_no_partial_spelling_when_excerpt_ends_mid_name(self):
        decision, _ = draft("Ask Allie.", "well " * 20 + "spelled A L I C E.")
        decision.ask = AsyncMock(return_value=[0, 1, 1])
        await decision.review(2)
        decision.ask.assert_not_called()
        self.assertEqual(decision.draft.parts[1], "Ask Allie.")

    async def test_spelling_ends_at_a_sentence_boundary(self):
        from .revise import alternative_word
        for left, later, expected in [
            ("Ask Tony.", "She spells it T O N I. She lives nearby.", "Ask Toni."),
            ("Ask Tony.", "She spells it T O N I with an I.", "Ask Toni."),
            ("Ask Mark.", "He spells it M A R C. A friend called.", "Ask Marc."),
            ("Call Allie.", "Callie spells it C A L L I E.", "Call Callie."),
            ("We need the flower.", "Flour is in the cupboard.", "We need the flour."),
            ("We need to site the paper.", "Cite is spelled C I T E.", "We need to cite the paper."),
        ]:
            with self.subTest(left=left):
                self.assertEqual(alternative_word(left.split(), later.split()), expected.split())

    async def test_no_guess_at_an_unfinished_spelling_in_either_order(self):
        for before in (True, False):
            decision, _ = draft("Ask Mark.", "He spells it M A R")
            text = decision.draft
            def continue_spelling():
                text.heard({"type": "segment", "id": 3, "state": "pending", "text": "",
                            "from": 236800, "to": 247800})
                text.answer(3, "C.")
            if before:
                continue_spelling()
            decision.ask = AsyncMock(return_value=[0, 1, 1])
            await decision.review(2)
            if not before:
                continue_spelling()
            self.assertEqual(text.parts[1], "Ask Mark.")
            decision.ask.assert_not_called()

    async def test_an_extra_letter_invalidates_a_punctuated_spelling(self):
        for timing in ("first", "during", "last"):
            decision, events = draft("Ask Mark.", "He spells it M A R.")
            text = decision.draft

            def third():
                text.heard({"type": "segment", "id": 3, "state": "pending", "text": "",
                            "from": 236800, "to": 247800})
                text.answer(3, "C.")

            async def answer(pair):
                if timing == "during":
                    third()
                return [0, 1, 1]

            decision.ask = answer
            if timing == "first":
                third()
            await decision.review(2)
            if timing == "last":
                self.assertEqual(text.parts[1], "Ask Mar.")
                third()
                self.assertEqual(events[-1]["text"], "Ask Mark.")
            self.assertEqual(text.parts[1], "Ask Mark.")

    async def test_dotted_spelling_can_continue_after_the_excerpt(self):
        decision, _ = draft("Ask Allie.", "well " * 20 + "spelled A. L. I. C. E.")
        decision.ask = AsyncMock(return_value=[0, 1, 1])
        await decision.review(2)
        decision.ask.assert_not_called()
        self.assertEqual(decision.draft.parts[1], "Ask Allie.")
