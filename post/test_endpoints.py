"""What each endpoint posts, what it reads back and what it refuses before posting. No network."""
import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import endpoints
from .catalog_fixture import listed
from .conversation import Conversation, Role
from .endpoints import (ANTHROPIC_MESSAGES, CODEX_RESPONSES, OPENAI_RESPONSES, OPENAI_COMPLETIONS, OPENROUTER_COMPLETIONS, OPENROUTER_RESPONSES, Anonymous, Effort,
                        Incomplete, Key, NoSignIn, CompletionsEndpoint, Protocol, Refused, Request, ResponsesEndpoint, Speed, Thinking, Tier, TokenCommand,
                        Unreachable, Unsupported, Usage)
from .stand_in import StandIn


def chat():
    talk = Conversation(system="Be brief.")
    talk.append_user("hello")
    talk.append_assistant("hi")
    talk.append_user("again")
    return talk


class Where(unittest.TestCase):
    def test_an_endpoint_says_where_it_goes_which_protocol_and_who_pays(self):
        self.assertEqual(str(ANTHROPIC_MESSAGES), "ANTHROPIC_MESSAGES: POST https://api.anthropic.com/v1/messages · "
                                         "Messages protocol · paid by the saved anthropic key")
        self.assertEqual(str(CODEX_RESPONSES), "CODEX_RESPONSES: POST https://chatgpt.com/backend-api/codex/responses · "
                                     "Responses protocol · paid by the ChatGPT subscription (npi token openai-codex)")
        self.assertEqual([(e.url.split("/", 2)[2], e.protocol) for e in endpoints.TEXT], [
            ("api.anthropic.com/v1/messages", Protocol.MESSAGES),
            ("api.openai.com/v1/responses", Protocol.RESPONSES),
            ("api.openai.com/v1/chat/completions", Protocol.CHAT_COMPLETIONS),
            ("chatgpt.com/backend-api/codex/responses", Protocol.RESPONSES),
            ("openrouter.ai/api/v1/chat/completions", Protocol.CHAT_COMPLETIONS),
            ("openrouter.ai/api/v1/responses", Protocol.RESPONSES),
            ("api.x.ai/v1/chat/completions", Protocol.CHAT_COMPLETIONS),
            ("127.0.0.1:8800/v1/chat/completions", Protocol.CHAT_COMPLETIONS)])
        self.assertEqual(str(endpoints.XAI_COMPLETIONS), "XAI_COMPLETIONS: POST https://api.x.ai/v1/chat/completions · "
                                                         "Chat Completions protocol · paid by the xAI sign-in that npi keeps")
        self.assertTrue(all(e.protocol is Protocol.DECISIONS for e in endpoints.DECISIONS))


class Payloads(unittest.TestCase):
    """payload() is exactly what send() posts, so these are the requests."""

    def setUp(self):
        listed(self, {})

    def test_messages_puts_the_system_prompt_in_its_own_field(self):
        self.assertEqual(ANTHROPIC_MESSAGES.request(chat(), model="claude-haiku-5-5").body, {
            "model": "claude-haiku-5-5", "max_tokens": 16000, "system": "Be brief.",
            "messages": [{"role": "user", "content": "hello"}, {"role": "assistant", "content": "hi"},
                         {"role": "user", "content": "again"}]})

    def test_responses_puts_it_in_instructions(self):
        self.assertEqual(OPENAI_RESPONSES.request(chat(), model="gpt-6-luna").body, {
            "model": "gpt-6-luna", "instructions": "Be brief.", "store": False,
            "input": [{"role": "user", "content": [{"type": "input_text", "text": "hello"}]},
                      {"role": "assistant", "content": [{"type": "output_text", "text": "hi"}]},
                      {"role": "user", "content": [{"type": "input_text", "text": "again"}]}]})

    def test_chat_completions_puts_it_first_as_a_system_message(self):
        self.assertEqual(OPENAI_COMPLETIONS.request(chat(), model="gpt-6-luna").body, {
            "model": "gpt-6-luna", "messages": [
                {"role": "system", "content": "Be brief."}, {"role": "user", "content": "hello"},
                {"role": "assistant", "content": "hi"}, {"role": "user", "content": "again"}]})

    def test_no_system_prompt_sends_none(self):
        talk = Conversation()
        talk.append_user("x")
        self.assertNotIn("system", ANTHROPIC_MESSAGES.request(talk, model="m").body)
        self.assertNotIn("instructions", OPENAI_RESPONSES.request(talk, model="m").body)
        self.assertEqual(OPENROUTER_COMPLETIONS.request(talk, model="m").body["messages"], [{"role": "user", "content": "x"}])

    def test_every_setting_has_its_own_spelling_per_protocol_and_an_unset_one_is_not_sent(self):
        self.assertEqual(ANTHROPIC_MESSAGES.request(chat(), model="m", speed=Speed.FAST).body["speed"], "fast")
        made = ANTHROPIC_MESSAGES.request(chat(), model="m", effort=Effort.LOW, thinking=Thinking.ADAPTIVE, tier=Tier.AUTO,
                                 cache=True, max_tokens=900).body
        self.assertEqual({k: made[k] for k in ("output_config", "thinking", "service_tier", "cache_control", "max_tokens")},
                         {"output_config": {"effort": "low"}, "thinking": {"type": "adaptive"}, "service_tier": "auto",
                          "cache_control": {"type": "ephemeral"}, "max_tokens": 900})
        made = OPENAI_RESPONSES.request(chat(), model="m", effort="low", tier="priority", cache=True, max_tokens=900,
                              store=True, previous="resp_1").body
        self.assertEqual((made["reasoning"], made["service_tier"], made["max_output_tokens"], made["store"],
                          made["previous_response_id"]), ({"effort": "low"}, "priority", 900, True, "resp_1"))
        self.assertRegex(made["prompt_cache_key"], r"^gruve-[0-9a-f]{24}$")
        self.assertEqual(made["prompt_cache_key"], OPENAI_RESPONSES.request(chat(), model="m", cache=True).body["prompt_cache_key"])
        made = OPENAI_COMPLETIONS.request(chat(), model="m", effort=Effort.HIGH, tier=Tier.FLEX, max_tokens=5, cache=True).body
        self.assertEqual((made["reasoning_effort"], made["service_tier"], made["max_completion_tokens"]), ("high", "flex", 5))
        self.assertIn("prompt_cache_key", made)
        made = OPENROUTER_COMPLETIONS.request(chat(), model="openai/gpt-6-luna", effort=Effort.MAX, max_tokens=5, cache=True).body
        self.assertEqual((made["reasoning"], made["max_tokens"]), ({"effort": "max"}, 5))
        self.assertEqual(made["messages"][-1]["content"],
                         [{"type": "text", "text": "again", "cache_control": {"type": "ephemeral"}}])
        self.assertEqual(OPENROUTER_RESPONSES.request(chat(), model="m", effort=Effort.LOW).body["reasoning"], {"effort": "low"})

    def test_codex_always_streams_never_stores_and_takes_its_own_tiers(self):
        made = CODEX_RESPONSES.request(chat(), model="gpt-6.2-sol", effort=Effort.LOW, tier=Tier.ULTRAFAST).body
        self.assertEqual((made["stream"], made["store"], made["service_tier"], made["instructions"]),
                         (True, False, "ultrafast", "Be brief."))
        with self.assertRaises(Unsupported) as error:
            CODEX_RESPONSES.check(model="gpt-6-luna", tier=Tier.FLEX)
        self.assertEqual(str(error.exception), "CODEX_RESPONSES does not take tier=Tier.FLEX. It takes Tier.PRIORITY or "
                         'Tier.ULTRAFAST. To send it anyway, use body={"service_tier": "flex"}.')
        with self.assertRaises(Unsupported) as error:
            CODEX_RESPONSES.check(model="gpt-6-luna", store=True)
        self.assertEqual(str(error.exception), "CODEX_RESPONSES does not take store=. Leave it out. It takes model, "
                         "effort, tier, max_tokens, cache, timeout, headers and body. To send the provider's own field "
                         'anyway, use body={"store": ...}.')
        self.assertEqual(CODEX_RESPONSES.request(chat(), model="m", max_tokens=64).body["max_output_tokens"], 64)

    def test_a_cache_mark_on_a_turn_becomes_that_protocols_cache_point(self):
        talk = chat()
        talk.turns[0].cache = True
        self.assertEqual(ANTHROPIC_MESSAGES.request(talk, model="m").body["messages"][0]["content"],
                         [{"type": "text", "text": "hello", "cache_control": {"type": "ephemeral"}}])
        made = OPENAI_RESPONSES.request(talk, model="m").body
        self.assertEqual(made["input"][0]["content"][0]["prompt_cache_breakpoint"], {"mode": "explicit"})
        self.assertEqual(made["prompt_cache_options"], {"mode": "explicit"})
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            self.assertNotIn("prompt_cache_options", CODEX_RESPONSES.request(talk, model="m").body)  # It refuses them.
        self.assertIn("CODEX_RESPONSES cannot cache up to a chosen turn", errors.getvalue())
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            made = OPENAI_COMPLETIONS.request(talk, model="m").body
        self.assertEqual(made["messages"][1], {"role": "user", "content": "hello"})
        self.assertEqual(errors.getvalue(), "gruve.post: OPENAI_COMPLETIONS cannot cache up to a chosen turn. The cache "
                         "marks on turns were left out. cache=True still asks it to cache the whole prefix.\n")
        self.assertTrue(talk.turns[0].cache)  # Building a request never changes the conversation.

    def test_a_system_turn_in_the_middle_is_sent_where_it_stands(self):
        talk = chat()
        talk.append_system("Answer in French.")
        self.assertEqual(ANTHROPIC_MESSAGES.request(talk, model="m").body["messages"][-1], {"role": "system", "content": "Answer in French."})
        self.assertEqual(OPENAI_COMPLETIONS.request(talk, model="m").body["messages"][-1], {"role": "system", "content": "Answer in French."})
        self.assertEqual(CODEX_RESPONSES.request(talk, model="m").body["input"][-1],
                         {"role": "system", "content": [{"type": "input_text", "text": "Answer in French."}]})

    def test_an_endpoint_that_cannot_carry_it_moves_it_and_says_so_once(self):
        strict = CompletionsEndpoint("Strict server", "http://localhost:1/v1/chat/completions")
        strict.system_turns = False
        talk = chat()
        talk.append_system("Answer in French.")
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            made = strict.request(talk, model="m").body
        self.assertEqual(made["messages"][0], {"role": "system", "content": "Be brief.\n\nAnswer in French."})
        self.assertEqual([m["role"] for m in made["messages"]], ["system", "user", "assistant", "user"])
        self.assertEqual(errors.getvalue(), "gruve.post: Strict server takes no system turn in the middle. "
                                            "1 of them moved into the system prompt.\n")

    def test_body_adds_replaces_and_removes_top_level_fields(self):
        made = ANTHROPIC_MESSAGES.request(chat(), model="m", effort=Effort.LOW,
                                 body={"speed": "fast", "max_tokens": 45, "output_config": None}).body
        self.assertEqual((made["speed"], made["max_tokens"]), ("fast", 45))
        self.assertNotIn("output_config", made)


class Checks(unittest.TestCase):
    """A wrong setting is found before the request, with a sentence that says what to change."""

    def setUp(self):
        listed(self)

    def refused(self, endpoint, **settings):
        with self.assertRaises(Unsupported) as error:
            endpoint.check(**settings)
        return str(error.exception)

    def test_the_saved_model_list_rules_out_what_the_provider_reports_as_unsupported(self):
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-opus-5-5", thinking=Thinking.DISABLED),
                         "ANTHROPIC_MESSAGES: claude-opus-5-5 does not take thinking=Thinking.DISABLED. It takes Thinking.ADAPTIVE. "
                         "That is what the saved model list says. To send it anyway, write the provider's own field in body={...}.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-opus-4-6", effort=Effort.XHIGH),
                         "ANTHROPIC_MESSAGES: claude-opus-4-6 does not take effort=Effort.XHIGH. It takes Effort.LOW, Effort.MEDIUM, "
                         "Effort.HIGH or Effort.MAX. That is what the saved model list says. To send it anyway, write the "
                         "provider's own field in body={...}.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-4-5", effort=Effort.LOW),
                         "ANTHROPIC_MESSAGES: claude-haiku-4-5 takes no effort setting. Leave effort= out. That is what the saved "
                         "model list says. To send it anyway, write the provider's own field in body={...}.")
        ANTHROPIC_MESSAGES.check(model="claude-haiku-5-5", thinking=Thinking.DISABLED, effort=Effort.LOW)
        ANTHROPIC_MESSAGES.check(model="claude-from-next-year", thinking=Thinking.DISABLED)  # Unknown is allowed.

    def test_the_endpoint_rules_out_what_it_does_not_take_and_names_the_way_around(self):
        self.assertEqual(self.refused(OPENAI_RESPONSES, model="gpt-6-luna", thinking=Thinking.ADAPTIVE),
                         "OPENAI_RESPONSES does not take thinking=. Leave it out. Use effort= for reasoning. It takes model, "
                         "effort, tier, max_tokens, store, previous, cache, timeout, headers and body. To send a field in "
                         "the provider's own words, use body={...}.")
        # The plain word and the name as the tables print it mean the member.
        for written in (Effort.HIGH, "high", "HIGH"):
            self.assertEqual(OPENROUTER_COMPLETIONS.request(chat(), model="m", effort=written).body["reasoning"], {"effort": "high"})
        self.assertIn("effort='enormous' is not a value of Effort. Choose one of Effort.NONE,", self.refused(OPENAI_RESPONSES, model="m", effort="enormous"))
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", tier=Tier.PRIORITY),
                         "ANTHROPIC_MESSAGES does not take tier=Tier.PRIORITY. It takes Tier.AUTO or Tier.STANDARD_ONLY. "
                         'To send it anyway, use body={"service_tier": "priority"}.')
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", effort=Effort.NONE),
                         "ANTHROPIC_MESSAGES does not take effort=Effort.NONE. It takes Effort.LOW, Effort.MEDIUM, Effort.HIGH, "
                         "Effort.XHIGH or Effort.MAX. To send it anyway, write the provider's own field in body={...}.")
        self.assertIn("OPENROUTER_COMPLETIONS does not take tier=. Leave it out. It takes model, effort, max_tokens, cache,",
                      self.refused(OPENROUTER_COMPLETIONS, model="openai/gpt-6-luna", tier=Tier.PRIORITY))
        self.assertIn("XAI_COMPLETIONS does not take effort=. Leave it out. It takes model, max_tokens, cache,",
                      self.refused(endpoints.XAI_COMPLETIONS, model="grok-4.20-0309-non-reasoning", effort=Effort.LOW))
        self.assertIn("ANTHROPIC_MESSAGES does not take previous=.", self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", previous="x"))
        self.assertEqual(self.refused(OPENAI_RESPONSES, model="gpt-6-luna", previous="resp_1"),
                         "OPENAI_RESPONSES: previous= continues a stored conversation, so pass store=True with it, "
                         "as on the request that returned that id.")
        # A name GRUVE has never heard of is not a TypeError from Python. It gets the same sentence.
        self.assertIn("OPENAI_RESPONSES does not take temprature=.", self.refused(OPENAI_RESPONSES, model="m", temprature=1))

    def test_the_settings_class_is_the_one_table_for_the_editor_and_for_the_check(self):
        self.assertEqual(CODEX_RESPONSES.takes("tier"), (Tier.PRIORITY, Tier.ULTRAFAST))
        self.assertEqual(OPENROUTER_RESPONSES.takes("tier"), ())
        self.assertEqual(ANTHROPIC_MESSAGES.takes("speed"), tuple(Speed))
        import typing
        for endpoint in endpoints.TEXT:
            hints = typing.get_type_hints(type(endpoint).send)
            self.assertIs(typing.get_args(hints["settings"])[0], endpoint.Settings, endpoint.name)
            self.assertEqual(typing.get_type_hints(type(endpoint).request)["settings"], hints["settings"])

    def test_a_misspelt_word_lists_the_words_that_exist(self):
        self.assertEqual(self.refused(OPENAI_RESPONSES, model="gpt-6-luna", effort="lowest"),
                         "effort='lowest' is not a value of Effort. Choose one of Effort.NONE, Effort.MINIMAL, "
                         "Effort.LOW, Effort.MEDIUM, Effort.HIGH, Effort.XHIGH, Effort.MAX.")
        self.assertIn("for example model='claude-haiku-5-5'", self.refused(ANTHROPIC_MESSAGES, model=None))
        self.assertIn("max_tokens= is a whole number above zero", self.refused(OPENAI_RESPONSES, model="m", max_tokens=0))

    def test_send_checks_before_anything_is_posted(self):
        import asyncio
        with StandIn() as provider:
            with self.assertRaises(Unsupported):
                asyncio.run(ANTHROPIC_MESSAGES.send(chat(), model="claude-opus-5-5", thinking="disabled"))
            with self.assertRaisesRegex(Unsupported, "the conversation has no turns. Add one with chat.append_user"):
                asyncio.run(OPENAI_RESPONSES.send(Conversation("S"), model="gpt-6-luna"))
            with self.assertRaisesRegex(TypeError, "Pass a Conversation"):
                asyncio.run(OPENAI_RESPONSES.send("just text", model="gpt-6-luna"))
        self.assertEqual(provider.requests, [])


class Sending(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        listed(self, {})

    async def test_the_same_call_reaches_every_endpoint_and_reads_the_same_reply(self):
        models = ["claude-haiku-5-5", "gpt-6-luna", "gpt-6-luna", "gpt-6-luna", "openai/gpt-6-luna", "openai/gpt-6-luna",
                  "grok-4.20-0309-non-reasoning", "neoproxy/claude/claude-haiku-5-5"]
        with StandIn(answer=lambda request: request.text.upper(), usage=(100, 7, 60)) as provider:
            for endpoint, model in zip(endpoints.TEXT, models):
                talk = chat()
                reply = await endpoint.send(talk, model=model)
                self.assertEqual((reply.text, reply.model, reply.endpoint), ("AGAIN", model, endpoint))
                self.assertEqual(reply.usage, Usage(input=100, output=7, cached=60))
                self.assertEqual((reply.turn.role, reply.turn.content), (Role.ASSISTANT, "AGAIN"))
                self.assertTrue(reply.id.startswith("stand-in-"))
                self.assertIs(reply.raw["id"], reply.id)
                self.assertGreaterEqual(reply.seconds, 0)
                self.assertEqual(len(talk), 3)  # send() never changes the conversation.
        self.assertEqual([r.url for r in provider.requests], [e.url for e in endpoints.TEXT])
        for request in provider.requests:
            self.assertEqual((request.system, request.turns),
                             ("Be brief.", [("user", "hello"), ("assistant", "hi"), ("user", "again")]))
        self.assertEqual(provider.requests[0].headers["anthropic-version"], "2023-06-01")

    async def test_real_usage_shapes_are_read_under_the_same_names(self):
        messages = {"id": "m", "model": "x", "stop_reason": "end_turn", "content": [{"type": "thinking", "thinking": ""},
                    {"type": "text", "text": "ok"}], "usage": {
                        "input_tokens": 32, "cache_creation_input_tokens": 500, "cache_read_input_tokens": 1000,
                        "output_tokens": 137, "output_tokens_details": {"thinking_tokens": 131}}}
        self.assertEqual(ANTHROPIC_MESSAGES._parse(messages)[1], Usage(1532, 137, 1000, 500, 131))
        responses = {"id": "r", "status": "completed", "output": [
            {"type": "reasoning", "content": []},
            {"type": "message", "content": [{"type": "output_text", "text": "ok"}]}], "usage": {
                "input_tokens": 34, "input_tokens_details": {"cached_tokens": 20, "cache_write_tokens": 4},
                "output_tokens": 35, "output_tokens_details": {"reasoning_tokens": 28}}}
        self.assertEqual(OPENAI_RESPONSES._parse(responses)[1], Usage(34, 35, 20, 4, 28))
        chat_reply = {"id": "c", "choices": [{"finish_reason": "stop", "message": {"content": "ok", "refusal": None}}],
                      "usage": {"prompt_tokens": 15, "completion_tokens": 4, "prompt_tokens_details": {"cached_tokens": 3},
                                "completion_tokens_details": {"reasoning_tokens": 1}}}
        self.assertEqual(OPENAI_COMPLETIONS._parse(chat_reply)[1], Usage(15, 4, 3, 0, 1))

    async def test_a_request_can_be_read_changed_and_sent(self):
        with StandIn(answer="fast answer") as provider:
            request = ANTHROPIC_MESSAGES.request(chat(), model="claude-opus-5-5", headers={"anthropic-beta": "fast-mode-2026-02-01"})
            self.assertEqual((request.url, request.headers), ("https://api.anthropic.com/v1/messages", {
                "anthropic-version": "2023-06-01", "anthropic-beta": "fast-mode-2026-02-01"}))
            printed = str(request)
            self.assertEqual(printed.splitlines()[:4], ["POST https://api.anthropic.com/v1/messages",
                             "sign-in: the saved anthropic key", "anthropic-version: 2023-06-01",
                             "anthropic-beta: fast-mode-2026-02-01"])
            self.assertEqual(json.loads(printed.split("\n\n", 1)[1]), request.body)
            self.assertNotIn("stand-in", printed)  # The secret is added while sending and is never printed.
            request.body["speed"] = "fast"
            reply = await request.send()
        self.assertEqual((reply.text, reply.request, reply.endpoint), ("fast answer", request, ANTHROPIC_MESSAGES))
        sent = provider.requests[0]
        self.assertEqual((sent.body, sent.headers["anthropic-beta"], sent.headers["authorization"]),
                         (request.body, "fast-mode-2026-02-01", "Bearer stand-in"))
        with StandIn() as provider:
            # One written by hand. Nothing is added to the body and nothing in it is checked.
            raw = await Request(OPENAI_RESPONSES, {"anything": ["I", "like"]}).send_raw()
        self.assertEqual((provider.requests[0].body, raw["status"]), ({"anything": ["I", "like"]}, "completed"))

    async def test_send_is_request_then_send_and_her_own_sign_in_header_wins(self):
        with StandIn() as provider:
            await OPENAI_RESPONSES.send(chat(), model="m", effort=Effort.LOW, timeout=7)
            await OPENAI_RESPONSES.request(chat(), model="m", effort=Effort.LOW, timeout=7).send()
            await OPENAI_RESPONSES.send(chat(), model="m", headers={"Authorization": "Bearer mine"})
        first, second, third = provider.requests
        self.assertEqual((first.body, first.headers), (second.body, second.headers))
        self.assertEqual({k.lower(): v for k, v in third.headers.items()}["authorization"], "Bearer mine")
        self.assertEqual(OPENAI_RESPONSES.request(chat(), model="m", timeout=7).timeout, 7)
        with self.assertRaisesRegex(TypeError, "OPENAI_DECISIONS answers with probabilities, not with text. Use send_raw"):
            await endpoints.OPENAI_DECISIONS.request({"a": "Is it?"}, "text", model="m").send()

    async def test_headers_and_body_of_send_reach_the_provider(self):
        with StandIn() as provider:
            await ANTHROPIC_MESSAGES.send(chat(), model="m", headers={"anthropic-beta": "x"}, body={"speed": "fast"})
        self.assertEqual((provider.requests[0].headers["anthropic-beta"], provider.requests[0].body["speed"]), ("x", "fast"))

    async def test_a_refusal_carries_the_providers_own_sentence(self):
        with StandIn(answer=lambda request: (400, "thinking.type.disabled is not supported for this model")):
            with self.assertRaises(Refused) as error:
                await ANTHROPIC_MESSAGES.send(chat(), model="claude-next")
        self.assertEqual((error.exception.status, error.exception.reason),
                         (400, "thinking.type.disabled is not supported for this model"))
        self.assertEqual(str(error.exception), "ANTHROPIC_MESSAGES refused the request (HTTP 400). It said: "
                                               "thinking.type.disabled is not supported for this model")

    async def test_an_unfinished_answer_says_how_it_stopped(self):
        async def answered(endpoint, raw):
            async def exchange(url, headers, body, seconds=None):
                return 200, "application/json", json.dumps(raw).encode()
            with StandIn(), patch.object(endpoints, "_exchange", exchange):
                return await endpoint.send(chat(), model="m")
        cut = {"id": "m", "stop_reason": "max_tokens", "content": [{"type": "text", "text": "half"}]}
        with self.assertRaisesRegex(Incomplete, r"stopped early \(stop_reason=max_tokens\). Raise max_tokens=."):
            await answered(ANTHROPIC_MESSAGES, cut)
        with self.assertRaisesRegex(Incomplete, r"OPENAI_RESPONSES: the answer stopped early \(max_output_tokens\)"):
            await answered(OPENAI_RESPONSES, {"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"}, "output": []})
        with self.assertRaisesRegex(Incomplete, r"finish_reason=length"):
            await answered(OPENAI_COMPLETIONS, {"choices": [{"finish_reason": "length", "message": {"content": "ha"}}]})
        with self.assertRaisesRegex(Incomplete, "the answer has no text"):
            await answered(ANTHROPIC_MESSAGES, {"stop_reason": "end_turn", "content": []})
        with self.assertRaisesRegex(Unreachable, "not the JSON this protocol uses"):
            await answered(OPENAI_COMPLETIONS, {"surprise": True})

    async def test_a_stream_without_its_final_text_is_assembled_from_the_pieces(self):
        events = [{"type": "response.output_text.delta", "delta": "he"}, {"type": "response.output_text.delta", "delta": "y"},
                  {"type": "response.completed", "response": {"id": "r", "status": "completed", "output": []}}]
        raw = "".join(f"data: {json.dumps(e)}\r\n\r\n" for e in events).encode()

        async def exchange(url, headers, body, seconds=None):
            return 200, "text/event-stream", raw
        with StandIn(), patch.object(endpoints, "_exchange", exchange):
            reply = await CODEX_RESPONSES.send(chat(), model="gpt-6-luna")
        self.assertEqual(reply.text, "hey")

        async def failing(url, headers, body, seconds=None):
            return 200, "text/event-stream", b'data: {"type":"response.failed","response":{"error":{"message":"overloaded"}}}\n\n'
        with StandIn(), patch.object(endpoints, "_exchange", failing):
            with self.assertRaisesRegex(Incomplete, "the stream ended with response.failed. It said: overloaded"):
                await CODEX_RESPONSES.send(chat(), model="gpt-6-luna")


class SignIns(unittest.IsolatedAsyncioTestCase):
    async def test_a_missing_key_says_how_to_add_it(self):
        with patch("gruve.core.signin.keys.load_key", side_effect=RuntimeError("x")):
            with self.assertRaises(NoSignIn) as error:
                Key("anthropic").headers()
        self.assertEqual(str(error.exception), "No anthropic key is saved. Add one with: gruve keys set anthropic")
        with patch("gruve.core.signin.keys.load_key", return_value="secret"):
            self.assertEqual(Key("openai").headers(), {"authorization": "Bearer secret"})
            self.assertEqual(ANTHROPIC_MESSAGES.signin.headers(), {"x-api-key": "secret"})

    async def test_a_token_program_is_run_and_its_failure_is_named(self):
        self.assertEqual(TokenCommand(("printf", "tok")).headers(), {"authorization": "Bearer tok"})
        with self.assertRaisesRegex(NoSignIn, "`false` did not print a token. Sign in with that tool first."):
            TokenCommand(("false",)).headers()
        with self.assertRaisesRegex(NoSignIn, "Could not run `gruve-no-such-program x`"):
            TokenCommand(("gruve-no-such-program", "x")).headers()

    async def test_a_token_is_kept_only_while_it_says_it_is_valid(self):
        import base64
        import time

        def jwt(expires):
            part = base64.urlsafe_b64encode(json.dumps({"exp": expires}).encode()).decode().rstrip("=")
            return f"h.{part}.s"
        with tempfile.TemporaryDirectory() as runtime, patch.dict(os.environ, {"XDG_RUNTIME_DIR": runtime}):
            count = os.path.join(runtime, "count")
            script = f'echo x >> {count}; printf %s "$TOKEN"'
            fresh, stale = jwt(time.time() + 3600), jwt(time.time() + 30)
            with patch.dict(os.environ, {"TOKEN": fresh}):
                signin = TokenCommand(("sh", "-c", script), cache=True)
                self.assertEqual(signin.headers(), signin.headers())
                self.assertEqual(Path(count).read_text(), "x\n")  # The second request used the kept token.
                kept, = [os.path.join(base, name) for base, _, names in os.walk(os.path.join(runtime, "gruve")) for name in names]
                self.assertEqual(os.stat(kept).st_mode & 0o777, 0o600)
                signin.headers(fresh=True)
                self.assertEqual(Path(count).read_text(), "x\nx\n")
            with patch.dict(os.environ, {"TOKEN": stale}):
                other = TokenCommand(("sh", "-c", script + " "), cache=True)
                other.headers(), other.headers()
                self.assertEqual(Path(count).read_text(), "x\n" * 4)  # About to expire, so never kept.
            plain = TokenCommand(("sh", "-c", script + "  "))
            with patch.dict(os.environ, {"TOKEN": fresh}):
                plain.headers(), plain.headers()
            self.assertEqual(Path(count).read_text(), "x\n" * 6)

    async def test_a_stale_kept_token_is_fetched_again_once(self):
        calls = []

        class Counting(TokenCommand):
            def headers(self, *, fresh=False):
                calls.append(fresh)
                return {"authorization": "Bearer " + ("new" if fresh else "old")}

        async def exchange(url, headers, body, seconds=None):
            if headers["authorization"] == "Bearer old":
                return 401, "application/json", b'{"detail":"expired"}'
            return 200, "application/json", b'{"ok":true}'
        mine = ResponsesEndpoint("Mine", "https://example.test/v1/responses", Counting(("x",), cache=True))
        with patch.object(endpoints, "_exchange", exchange):
            self.assertEqual(await Request(mine, {}).send_raw(), {"ok": True})
        self.assertEqual(calls, [False, True])

    async def test_your_own_endpoint_is_one_call(self):
        local = CompletionsEndpoint("LOCAL", "http://localhost:8080/v1/chat/completions")
        self.assertEqual(str(local), "LOCAL: POST http://localhost:8080/v1/chat/completions · "
                                     "Chat Completions protocol · paid by no sign-in")
        with StandIn(answer="local") as provider:
            reply = await local.send(chat(), model="llama", effort=Effort.MAX, tier=Tier.SCALE)
        self.assertEqual((reply.text, provider.requests[0].url, "authorization" in provider.requests[0].headers),
                         ("local", "http://localhost:8080/v1/chat/completions", False))
        with self.assertRaisesRegex(ValueError, "the full address"):
            ResponsesEndpoint("X", "x.test/v1/responses")

        class Mine(ResponsesEndpoint):
            Settings = endpoints.CodexResponsesSettings
        self.assertEqual((Mine("M", "https://x.test/v1/responses").protocol, Mine("M", "https://x.test/r").takes("tier")),
                         (Protocol.RESPONSES, (Tier.PRIORITY, Tier.ULTRAFAST)))
