import asyncio
import unittest

from functools import partial

from . import endpoints
from .concurrent import fastest, race
from .conversation import Conversation
from .stand_in import StandIn


class Races(unittest.IsolatedAsyncioTestCase):
    async def test_bad_and_blank_candidates_never_beat_useful_text(self):
        released = asyncio.Event()

        async def bad():
            raise TimeoutError

        async def slow():
            try:
                await asyncio.Event().wait()
            finally:
                released.set()

        winner = await race(slow(), bad(), asyncio.sleep(0, result=" "), asyncio.sleep(.01, result="OK"), timeout=1)
        self.assertEqual(winner, "OK")
        self.assertTrue(released.is_set())

    async def test_policy_is_the_authors_and_exception_in_policy_propagates(self):
        self.assertEqual(await race(asyncio.sleep(0, result=0), asyncio.sleep(.01, result=2), accept=bool), 2)
        with self.assertRaises(ZeroDivisionError):
            await race(asyncio.sleep(0, result="OK"), accept=lambda _: 1 / 0)

    async def test_failures_and_deadline_are_distinct(self):
        async def unavailable():
            raise ConnectionError

        with self.assertRaises(ExceptionGroup) as group:
            await race(unavailable(), unavailable())
        self.assertEqual(len(group.exception.exceptions), 2)
        with self.assertRaises(ValueError):
            await race(asyncio.sleep(0))
        with self.assertRaises(TimeoutError):
            await race(asyncio.Event().wait(), timeout=.01)

    async def test_fastest_gives_every_sender_the_same_conversation_and_returns_the_first_answer(self):
        chat = Conversation(system="Fix it.").append_user("teh words")
        luna = partial(endpoints.OPENAI_RESPONSES.send, model="gpt-6-luna")
        haiku = partial(endpoints.ANTHROPIC_MESSAGES.send, model="claude-haiku-5-5")
        with StandIn(lambda request: "from " + request.model, delay=lambda request: .3 if "openai" in request.url else .05) as provider:
            reply = await fastest(luna, haiku, timeout=2)(chat)
        self.assertEqual((reply.text, reply.endpoint), ("from claude-haiku-5-5", endpoints.ANTHROPIC_MESSAGES))
        self.assertEqual([request.turns for request in provider.requests], [[("user", "teh words")]] * 2)
        with self.assertRaisesRegex(ValueError, "at least one sender"):
            fastest()
