"""Each kind of question has its own function and its own kind of answer. No network."""
import unittest

from . import endpoints, judges
from .endpoints import Unsupported
from .stand_in import StandIn

SCORES = {"Is this roleplay?": 0.9, "Is this code?": 0.2}


def by_question(request, name, question):
    for needle, score in {**SCORES, "A note to self": 0.3, "A message to somebody": 0.8, "Old topic": 0.1}.items():
        if needle in question:
            return score
    return 0.5


class Judges(unittest.IsolatedAsyncioTestCase):
    async def test_one_question_returns_one_number_on_either_decisions_api(self):
        with StandIn(score=by_question) as provider:
            openai = await judges.ask(endpoints.OPENAI_DECISIONS, "Is this roleplay?", "I draw my sword", model="gpt-6-luna")
            jev = await judges.ask(endpoints.OPENROUTER_DECISIONS, "Is this roleplay?", "I draw my sword",
                                   model="typesafe/jev-1.16")
        self.assertEqual((openai, jev), (0.9, 0.9))
        first, second = provider.requests
        self.assertEqual(first.url, "https://api.openai.com/v1/decisions")
        self.assertEqual(first.body, {"model": "gpt-6-luna", "input": "I draw my sword", "questions": [
            {"type": "predicate", "name": "answer", "instructions": "Is this roleplay?"}]})
        self.assertEqual(second.url, "https://openrouter.ai/api/v1/decisions")
        self.assertEqual(second.body, {"model": "typesafe/jev-1.16", "state": "I draw my sword", "questions": {
            "answer": {"type": "noul", "instructions": "Is this roleplay?"}}})

    async def test_several_questions_return_a_dictionary_by_name(self):
        with StandIn(score=by_question) as provider:
            result = await judges.ask_all(endpoints.OPENAI_DECISIONS, {"roleplay": "Is this roleplay?", "code": "Is this code?"},
                                          "text", model="gpt-6-luna")
        self.assertEqual(result, {"roleplay": 0.9, "code": 0.2})
        self.assertEqual(len(provider.requests), 1)

    async def test_picks_carry_a_name_a_score_and_every_score(self):
        options = {"notes": "A note to self", "chat": "A message to somebody"}
        with StandIn(score=by_question):
            one = await judges.pick_one(endpoints.OPENAI_DECISIONS, options, "tell Sam hi", model="gpt-6-luna")
            some = await judges.pick_several(endpoints.OPENAI_DECISIONS, options, "tell Sam hi", threshold=0.25,
                                             model="gpt-6-luna")
            none = await judges.pick_several(endpoints.OPENAI_DECISIONS, options, "tell Sam hi", threshold=0.95,
                                             model="gpt-6-luna")
        self.assertEqual((one.name, one.score, one.scores), ("chat", 0.8, {"notes": 0.3, "chat": 0.8}))
        self.assertEqual([p.name for p in some], ["chat", "notes"])
        self.assertEqual(none, [])

    async def test_rank_orders_candidates_and_takes_a_rubric_as_text_or_function(self):
        topics = {"old": "Old topic", "new": "Something else"}
        with StandIn(score=by_question) as provider:
            ranked = await judges.rank(endpoints.OPENROUTER_DECISIONS, topics, "text",
                                       rubric="Does this continue the topic?", model="typesafe/jev-1.16")
            await judges.rank(endpoints.OPENAI_DECISIONS, topics, "text", rubric=lambda d: f"About {d}?", model="m")
        self.assertEqual([(p.name, p.score) for p in ranked], [("new", 0.5), ("old", 0.1)])
        self.assertEqual(provider.requests[0].questions["c0"], "Does this continue the topic?\nCandidate: Old topic")
        self.assertEqual(provider.requests[1].questions, {"c0": "About Old topic?", "c1": "About Something else?"})

    async def test_a_text_endpoint_cannot_judge_and_a_decision_endpoint_cannot_converse(self):
        with self.assertRaisesRegex(TypeError, "A judge needs a decision endpoint: endpoints.OPENAI_DECISIONS"):
            await judges.ask(endpoints.OPENAI_RESPONSES, "q?", "x", model="gpt-6-luna")
        self.assertFalse(hasattr(endpoints.OPENAI_DECISIONS, "send"))
        self.assertFalse(set(endpoints.TEXT) & set(endpoints.DECISIONS))

    async def test_wrong_arguments_say_what_to_pass(self):
        with StandIn():
            with self.assertRaisesRegex(Unsupported, "dictionary of name to description"):
                await judges.pick_one(endpoints.OPENAI_DECISIONS, ["a", "b"], "x", model="m")
            with self.assertRaisesRegex(Unsupported, "threshold= is a number from 0 to 1"):
                await judges.pick_several(endpoints.OPENAI_DECISIONS, {"a": "b"}, "x", threshold=60, model="m")
            with self.assertRaisesRegex(TypeError, "pass said.text"):
                await judges.ask(endpoints.OPENAI_DECISIONS, "q?", object(), model="m")
            with self.assertRaisesRegex(Unsupported, "model= is the model's name as the provider writes it"):
                await judges.ask(endpoints.OPENAI_DECISIONS, "q?", "x", model="")

    async def test_a_malformed_answer_is_not_a_score(self):
        with StandIn(score=7):
            with self.assertRaisesRegex(endpoints.Unreachable, "one probability for each question"):
                await judges.ask(endpoints.OPENAI_DECISIONS, "q?", "x", model="m")
