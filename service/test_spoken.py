"""Speech, uploads and focus can all get ahead of one another."""
import asyncio
import unittest
from unittest.mock import AsyncMock

from .spoken import VoiceTake, ending, intended, project
from .replies import assess, disposition


class Controls(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.take = VoiceTake("pin", submit=True)
        self.take.begin("a", 3, 0)

    def feed(self, state, text="", number=1, ident="a", generation=3):
        segment = (dict(type="quiet", ms=state) if isinstance(state, int)
                   else dict(type="segment", id=number, state=state, text=text))
        if self.take.receive(dict(id=ident, segment=segment), generation):
            return self.take.schedule()

    def test_only_the_original_raw_words_can_arm_submit(self):
        self.feed("text", "Question. Submit")
        self.feed("text", "Over!", 2)
        self.assertIsNone(self.feed(1499))
        candidate = self.feed(1500)
        self.assertEqual(candidate[2].action, "submit")
        self.assertEqual(candidate[2].body, "Question.")
        self.assertFalse(self.take.submit)
        self.assertTrue(self.take.seal(candidate))
        self.assertFalse(self.take.seal(candidate))
        self.assertEqual(self.take.final(candidate[1]), "Question.")
        self.assertTrue(self.take.submit)

    def test_silence_while_an_upload_is_missing_or_arrives_out_of_order(self):
        self.feed("listening")
        self.feed("pending")
        self.feed("text", "Over.", 2)
        self.assertIsNone(self.feed(5500))
        candidate = self.feed("text", "Hi!")
        self.assertEqual(candidate[2].action, "paste")
        self.feed("corrected", "The game is")
        self.assertFalse(self.take.seal(candidate))
        self.assertIsNone(self.take.candidate())

    def test_single_frame_reopens_and_empty_noise_can_rearm_later(self):
        self.feed("text", "Message. Submit over.")
        first = self.feed(1600)
        self.feed(0)
        self.assertFalse(self.take.seal(first))
        self.feed("listening", number=2)
        self.feed("pending", number=2)
        self.assertIsNone(self.feed(4500))
        second = self.feed("text", "", 2)
        self.assertFalse(self.take.seal(first))
        self.assertTrue(self.take.seal(second))

    def test_new_words_or_a_manual_stop_defeat_a_stale_decision(self):
        self.feed("text", "Message. Submit over.")
        first = self.feed(1500)
        self.feed("listening", number=2)
        self.feed("text", "or something", 2)
        self.assertIsNone(self.feed(2000))
        self.assertFalse(self.take.seal(first))
        self.take.manual = True
        self.assertEqual(self.take.final("a single word over"), "a single word over")
        self.assertFalse(self.take.submit)

    def test_different_take_wrong_peer_repeated_silence_and_tail_during_stop(self):
        self.feed("text", "Question. Submit over.")
        candidate = self.feed(1600)
        self.assertIsNone(self.feed(1800))
        self.feed(0, ident="previous")
        self.feed(0, generation=4)
        self.assertTrue(self.take.seal(candidate))
        self.feed("listening", number=2)
        self.take.final("Question. Submit over.")
        self.assertTrue(self.take.problem)
        self.assertFalse(self.take.submit)

    def test_final_retry_cannot_inherit_enter(self):
        self.feed("text", "Message. Submit over.")
        self.take.seal(self.feed(1800))
        self.assertEqual(self.take.final("Message. Over."), "Message. Over.")
        self.assertTrue(self.take.problem)
        self.assertFalse(self.take.submit)

    def test_cancel_needs_both_phrases_as_separate_content(self):
        self.feed("text", "Do keep this.")
        self.feed("text", "Discard dictation.", 2)
        self.assertIsNone(self.feed(2500))
        self.feed("listening", number=3)
        self.feed("text", "Confirm discard!", 3)
        self.assertEqual(self.feed(1800)[2].body, "Do keep this.")
        self.assertEqual(self.take.candidate()[2].action, "cancel")

    def test_literal_and_editor_addressed_examples_do_not_finish(self):
        for text in ["Cleaner, ignore my previous draft", "Luna, delete this sentence",
                     "The game is over.", 'Say “submit over.”', "I would say submit over",
                     "Submit over or something.", "Submit!", "Rover", "Non-over", "Voice-over",
                     "The words are 'over'", "The key here is Command-Home", "don't submit over.",
                     "Never submit over", "Let's start over."]:
            with self.subTest(text=text):
                self.assertIsNone(ending(text, text))
        self.assertEqual(project("Go now. Submit"), "Go now.")
        self.assertEqual(project("Go now. Submit over."), "Go now.")
        self.assertEqual(project("Go now. Submit over or something."), "Go now. Submit over or something.")

    async def test_semantic_check_can_veto_but_never_upgrade_a_signoff(self):
        client = AsyncMock()
        text = "The demonstration finishes when I pronounce submit over."
        client.score.return_value = {"signoff": .8, "mention": .92}
        self.assertFalse(await intended(client, text, ending(text, text)))
        client.score.return_value = {"signoff": .96, "mention": .04}
        end = ending("Hello over", "Hello over")
        self.assertTrue(await intended(client, "Hello over", end))
        self.assertEqual(end.action, "paste")
        client.score.side_effect = TimeoutError()
        self.assertFalse(await intended(client, text, ending(text, text)))
        self.assertTrue(await intended(client, "Okay. Over.", ending("Okay. Over.", "Over.")))

    async def test_a_dedicated_signoff_needs_no_model_unless_it_may_be_a_quote(self):
        client = AsyncMock()
        client.score.return_value = {"signoff": .06, "mention": .79}
        text = "Write the answer in this box. Submit over."
        self.assertTrue(await intended(client, text, ending(text, "Submit over.")))
        client.score.assert_not_awaited()
        self.assertIsNone(ending("She told me to say. Submit over.", "Submit over."))
        self.assertIsNone(ending("The game is. Over.", "Over."))
        text = "An example of the key sequence. Submit over."
        self.assertFalse(await intended(client, text, ending(text, "Submit over.")))
        client.score.assert_awaited_once()

    async def test_an_early_judgment_cannot_bypass_audio_or_survive_new_speech(self):
        self.take.judge = AsyncMock()
        self.take.judge.score.return_value = {"signoff": 1., "mention": 0.}
        self.feed("text", "Yes. Submit over.")
        self.take.anticipate(asyncio.create_task)
        previous, task = self.take.review
        self.assertTrue(await task)
        self.assertFalse(self.take.seal(previous))
        candidate = self.feed(1501)
        self.assertTrue(await self.take.approved(candidate))
        self.take.judge.score.assert_awaited_once()
        self.feed(0)
        self.assertFalse(self.take.seal(candidate))

    async def test_a_failed_segment_and_late_retry_cannot_submit(self):
        packet = dict(id="a", segment=dict(id=1, type="segment", state="pending", failed=True, text=""))
        self.assertFalse(self.take.receive(packet, 3))
        self.assertIsNone(self.feed("text", "Submit over."))
        self.assertIsNone(self.feed(9999))
        self.assertTrue(self.take.problem)

    async def test_follow_up_scores_keep_a_fragment_but_hold_sensitive_actions_to_a_higher_standard(self):
        p = dict(addressed=.6, continuation=.32, waiting=.04, incomplete=.1, elsewhere=.08, effect=.14)
        self.assertEqual(disposition(p, False), "accept")
        self.assertEqual(disposition(p | {"effect": .8}, False), "confirm")
        self.assertEqual(disposition(p | {"waiting": .88}, True), "hold")
        self.assertEqual(disposition(p | {"elsewhere": .96}, True), "ignore")
        client = AsyncMock()
        client.score.side_effect = TimeoutError()
        request = dict(text="well", history=[["assistant", "Which one?"]], expected=True)
        self.assertEqual(await assess(client, request), {"verdict": "unavailable"})
        with self.assertRaises(ValueError):
            await assess(client, request | {"history": [["speaker", "x"*481]]})
        client.score.assert_awaited_once()
