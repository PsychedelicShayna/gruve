"""No network or real credentials. Exercise each request and response on the wire."""
import json
import unittest
from unittest.mock import patch

from . import HAIKU, JEV, LUNA, LUNA_DECISIONS, Model, Transcript, ask, judge, rank, request, respond
from .models import Refused, _reason


class ProviderCalls(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.enterContext(patch("gruve.core.signin.keys.load_key", return_value="stub"))
        self.transport = self.enterContext(patch("gruve.post.models._request"))

    def reply(self, **fields):
        self.transport.return_value = json.dumps(fields).encode()

    async def test_responses_exposes_native_metadata_and_explicit_continuation(self):
        final = dict(id="r2", status="completed", usage={"input_tokens_details": {"cached_tokens": 128}},
                     output=[dict(type="message", content=[dict(type="output_text", text="clean")])])
        events = [dict(type="response.output_text.delta", delta="clean"),
                  dict(type="response.completed", response=final)]
        self.transport.return_value = "".join("data: "+json.dumps(e)+"\n\n" for e in events).encode()
        history = Transcript(data={"turns": [{"role": "assistant", "content": "previous"}]}).data["turns"]
        result = await respond(LUNA, "test", history=history, instructions="Correct me",
                               body=dict(previous_response_id="r1", store=True, prompt_cache_key="v1"))
        self.assertEqual((result.text, result.id, result.raw), ("clean", "r2", final))
        self.assertEqual(result.usage["input_tokens_details"]["cached_tokens"], 128)
        host, path, _, body = self.transport.call_args.args
        self.assertEqual((host, path), ("api.openai.com", "/v1/responses"))
        self.assertEqual(body["input"], [dict(role="assistant", content="previous"), dict(role="user", content="test")])
        self.assertTrue(body["store"])
        self.assertEqual(body["prompt_cache_key"], "v1")
        self.assertEqual(body["previous_response_id"], "r1")
        self.assertEqual(len(history), 1)

    async def test_native_headers_and_overrides_allow_new_provider_options(self):
        self.reply(id="msg", content=[dict(type="text", text="done")], stop_reason="end_turn")
        result = await respond(HAIKU, "a", headers={"Anthropic-Beta": "example"},
                               body={"service_tier": "example", "output_config": None, "max_tokens": 45})
        self.assertEqual(result.text, "done")
        host, _, headers, data = self.transport.call_args.args
        self.assertEqual((host, headers["anthropic-beta"]), ("api.anthropic.com", "example"))
        self.assertNotIn("output_config", data)
        self.assertEqual((data["service_tier"], data["max_tokens"]), ("example", 45))

    async def test_chat_completions_and_raw_payloads(self):
        self.reply(id="chat", choices=[dict(finish_reason="stop", message=dict(content="text"))])
        router = Model("openrouter", "openai/gpt-6-luna")
        for model, path in [(router, "/api/v1/chat/completions"), (LUNA, "/v1/chat/completions")]:
            self.assertEqual("text", await ask(model, "new", api="chat/completions", instructions="Old",
                                               history=[dict(role="user", content="prior")]))
            _, actual, _, data = self.transport.call_args.args
            self.assertEqual(actual, path)
            self.assertEqual([x["content"] for x in data["messages"]], ["Old", "prior", "new"])
        self.reply(choices=[dict(finish_reason="length", message=dict(content="truncated"))])
        with self.assertRaises(RuntimeError):
            await ask(router, "new")
        self.reply(answers=[dict(type="choice", choice="notes")])
        raw = await request(LUNA_DECISIONS, dict(input="text", questions=[dict(type="choice")]))
        self.assertEqual(raw["answers"][0]["choice"], "notes")
        self.assertEqual(self.transport.call_args.args[1], "/v1/decisions")

    async def test_control_of_options_does_not_mix_auth_or_endpoint_roles(self):
        with self.assertRaises(TypeError):
            await ask(JEV, "speech")
        for options in (dict(headers={"Authorization": "oops"}), dict(api="decisions"),
                        dict(api="https://example.invalid"), dict(headers={"HOST": "other"})):
            with self.assertRaises(ValueError):
                await request(LUNA, {}, **options)
        self.transport.assert_not_called()

    async def test_anthropic_thinking_is_sent_only_when_the_author_chose_it(self):
        self.reply(stop_reason="end_turn", content=[dict(type="text", text="Done.")])
        await ask(Model("anthropic", "claude-opus-5-5"), "speech")  # Opus refuses "disabled".
        body = self.transport.call_args.args[3]
        self.assertNotIn("thinking", body)
        self.assertEqual(body["output_config"], dict(effort="low"))
        await ask(Model("anthropic", "claude-haiku-5-5", thinking="disabled"), "speech")
        self.assertEqual(self.transport.call_args.args[3]["thinking"], dict(type="disabled"))
        await ask(Model("anthropic", "claude-haiku-4-5"), "speech")
        self.assertFalse({"thinking", "output_config"} & set(self.transport.call_args.args[3]))

    def test_a_refusal_keeps_the_providers_sentence_on_one_short_line(self):
        raw = json.dumps(dict(error=dict(type="invalid_request_error", message="Not\n supported. " + "x" * 400)))
        error = Refused(400, _reason(raw.encode()))
        self.assertTrue(str(error).startswith("Provider HTTP 400. Not supported. x"))
        self.assertEqual(len(error.reason), 240)
        self.assertEqual(str(Refused(503, _reason(b"<html>"))), "Provider HTTP 503.")
        self.assertIsInstance(error, ValueError)

    async def test_named_candidates_get_independent_probabilities_and_stable_ties(self):
        self.reply(answers=[dict(name="c1", type="predicate", probability=.7),
                            dict(name="c0", type="predicate", probability=.3),
                            dict(name="c2", type="predicate", probability=.7)])
        ranked = await rank(LUNA_DECISIONS, "Continue what we were discussing",
                            {"1 st": "skiing", "b": "coding", "c": "music"},
                            rubric=lambda context: f"Does this follow a conversation about {context}?")
        self.assertEqual(list(ranked.items()), [("b", .7), ("c", .7), ("1 st", .3)])
        self.assertIn("skiing", self.transport.call_args.args[3]["questions"][0]["instructions"])
        self.transport.assert_awaited_once()
        self.reply(answers={"a": {"type": "noul", "noul": .1}, "b": {"type": "noul", "noul": .8}})
        probabilities = await judge(JEV, "one", {"a":"directed?", "b":"mentioned?"})
        self.assertEqual(probabilities, {"a": .1, "b": .8})
        self.assertEqual(self.transport.call_args.args[3]["state"], "one")
