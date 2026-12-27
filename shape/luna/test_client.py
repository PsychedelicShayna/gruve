import asyncio
import json
import unittest
from unittest.mock import patch

from .client import OpenAI, Unavailable, completion, lines, probabilities


class Stream:
    status_code = 200

    def __init__(self, *chunks):
        self.chunks = chunks

    async def aiter_bytes(self):
        for chunk in self.chunks:
            yield chunk

    async def __aenter__(self):
        return self

    async def __aexit__(self, *flags):
        pass


class Transport(unittest.IsolatedAsyncioTestCase):
    def test_named_probabilities_only(self):
        q = {"a": "", "b": ""}
        a = {"type": "predicate", "name": "a", "probability": .37}
        b = dict(a, name="b", probability=.81)
        self.assertEqual(probabilities({"answers": [b, a]}, q), {"a": .37, "b": .81})
        for values in ([a, a], [a], [a, dict(b, type="choice")], [a, b, b], [a, dict(b, name="c")]):
            with self.assertRaises(Unavailable):
                probabilities({"answers": values}, q)
        for value in (True, None, "1", 1.01, -1, float("inf"), float("nan")):
            with self.assertRaises(Unavailable):
                probabilities({"answers": [a, dict(b, probability=value)]}, q)

    async def test_no_partial_writer_completion(self):
        chunk = 'data: {"type":"response.output_text.delta","delta":"{\\"find\\":\\"猫\\"}"}\r\n\n'.encode()
        done = b'data: {"type":"response.completed","response":{"status":"completed"}}\n\n'
        parts = [chunk[:15], chunk[15:-8], chunk[-8:]]
        self.assertEqual(await completion(Stream(*parts, done)), {"find":"猫"})
        for extra in (b"", b"data: [DONE]\n", b'data: {"type":"response.failed"}\n'+done,
                      done.replace(b'"completed"', b'"incomplete"')):
            with self.assertRaises(Unavailable):
                await completion(Stream(*parts, extra))

    async def test_bound_before_newline(self):
        with self.assertRaises(Unavailable):
            async for _ in lines(Stream(b"a"*1_048_576, b"b")):
                pass

    async def test_direct_service_and_caching_no_server_conversation(self):
        api = OpenAI()
        with patch("gruve.shape.luna.client.load_key", return_value="dummy"), \
             patch.dict("sys.modules", {"httpx": unittest.mock.MagicMock()}) as modules:
            client = modules["httpx"].AsyncClient
            stream = client.return_value.stream
            stream.return_value = Stream(b'{"answers":[{"type":"predicate","name":"yes","probability":0.75}]}')
            self.assertEqual(await api.score("rubric", "example", {"yes":"Ready?"}), {"yes":.75})
            client.assert_called_once()
            options = client.call_args.kwargs
            self.assertFalse(options["trust_env"] or options["follow_redirects"])
            self.assertEqual(options["base_url"], "https://api.openai.com/v1/")
            self.assertEqual(stream.call_args.args, ("POST", "decisions"))
            stream.return_value = Stream(b'{"error":"never include dictated text in an error"}')
            stream.return_value.status_code = 400
            with self.assertRaisesRegex(Unavailable, "^Luna did not return a usable response$"):
                await api.write("rubric", "private")
            self.assertEqual(stream.call_args.args, ("POST", "responses"))
            body = stream.call_args.kwargs["json"]
            self.assertFalse(body["store"])
            self.assertEqual(body["service_tier"], "fast")
            self.assertEqual(json.loads(body["input"][1]["content"]), "private")
            self.assertNotIn("private", str(body["input"][0]))
            self.assertNotIn("previous_response_id", body)

    async def test_cancellation_is_not_a_provider_error(self):
        api = OpenAI()
        api.client = unittest.mock.MagicMock()
        api.client.stream.side_effect = asyncio.CancelledError
        with patch.dict("sys.modules", {"httpx": unittest.mock.MagicMock()}), self.assertRaises(asyncio.CancelledError):
            await api.write("rubric", "draft")
