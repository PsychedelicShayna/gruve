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
                        Incomplete, Key, NoSignIn, OpenAIEndpoint, Protocol, Refused, Thinking, Tier, TokenCommand,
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
        self.assertEqual(str(ANTHROPIC_MESSAGES), "Anthropic API: POST https://api.anthropic.com/v1/messages · "
                                         "Messages protocol · paid by the saved anthropic key")
        self.assertEqual(str(CODEX_RESPONSES), "Codex subscription: POST https://chatgpt.com/backend-api/codex/responses · "
                                     "Responses protocol · paid by the ChatGPT subscription (npi token openai-codex)")
        self.assertEqual([(e.url.split("/", 2)[2], e.protocol) for e in endpoints.TEXT], [
            ("api.anthropic.com/v1/messages", Protocol.MESSAGES),
            ("api.openai.com/v1/responses", Protocol.RESPONSES),
            ("api.openai.com/v1/chat/completions", Protocol.CHAT_COMPLETIONS),
            ("chatgpt.com/backend-api/codex/responses", Protocol.RESPONSES),
            ("openrouter.ai/api/v1/chat/completions", Protocol.CHAT_COMPLETIONS),
            ("openrouter.ai/api/v1/responses", Protocol.RESPONSES)])
        self.assertTrue(all(e.protocol is Protocol.DECISIONS for e in endpoints.DECISIONS))


class Payloads(unittest.TestCase):
    """payload() is exactly what send() posts, so these are the requests."""

    def setUp(self):
        listed(self, {})

    def test_messages_puts_the_system_prompt_in_its_own_field(self):
        self.assertEqual(ANTHROPIC_MESSAGES.payload(chat(), model="claude-haiku-5-5"), {
            "model": "claude-haiku-5-5", "max_tokens": 16000, "system": "Be brief.",
            "messages": [{"role": "user", "content": "hello"}, {"role": "assistant", "content": "hi"},
                         {"role": "user", "content": "again"}]})

    def test_responses_puts_it_in_instructions(self):
        self.assertEqual(OPENAI_RESPONSES.payload(chat(), model="gpt-6-luna"), {
            "model": "gpt-6-luna", "instructions": "Be brief.", "store": False,
            "input": [{"role": "user", "content": [{"type": "input_text", "text": "hello"}]},
                      {"role": "assistant", "content": [{"type": "output_text", "text": "hi"}]},
                      {"role": "user", "content": [{"type": "input_text", "text": "again"}]}]})

    def test_chat_completions_puts_it_first_as_a_system_message(self):
        self.assertEqual(OPENAI_COMPLETIONS.payload(chat(), model="gpt-6-luna"), {
            "model": "gpt-6-luna", "messages": [
                {"role": "system", "content": "Be brief."}, {"role": "user", "content": "hello"},
                {"role": "assistant", "content": "hi"}, {"role": "user", "content": "again"}]})

    def test_no_system_prompt_sends_none(self):
        talk = Conversation()
        talk.append_user("x")
        self.assertNotIn("system", ANTHROPIC_MESSAGES.payload(talk, model="m"))
        self.assertNotIn("instructions", OPENAI_RESPONSES.payload(talk, model="m"))
        self.assertEqual(OPENROUTER_COMPLETIONS.payload(talk, model="m")["messages"], [{"role": "user", "content": "x"}])

    def test_every_setting_has_its_own_spelling_per_protocol_and_an_unset_one_is_not_sent(self):
        made = ANTHROPIC_MESSAGES.payload(chat(), model="m", effort=Effort.LOW, thinking=Thinking.ADAPTIVE, tier=Tier.AUTO,
                                 cache=True, max_tokens=900)
        self.assertEqual({k: made[k] for k in ("output_config", "thinking", "service_tier", "cache_control", "max_tokens")},
                         {"output_config": {"effort": "low"}, "thinking": {"type": "adaptive"}, "service_tier": "auto",
                          "cache_control": {"type": "ephemeral"}, "max_tokens": 900})
        made = OPENAI_RESPONSES.payload(chat(), model="m", effort="low", tier="priority", cache=True, max_tokens=900,
                              store=True, previous="resp_1")
        self.assertEqual((made["reasoning"], made["service_tier"], made["max_output_tokens"], made["store"],
                          made["previous_response_id"]), ({"effort": "low"}, "priority", 900, True, "resp_1"))
        self.assertRegex(made["prompt_cache_key"], r"^gruve-[0-9a-f]{24}$")
        self.assertEqual(made["prompt_cache_key"], OPENAI_RESPONSES.payload(chat(), model="m", cache=True)["prompt_cache_key"])
        made = OPENAI_COMPLETIONS.payload(chat(), model="m", effort=Effort.HIGH, tier=Tier.FLEX, max_tokens=5, cache=True)
        self.assertEqual((made["reasoning_effort"], made["service_tier"], made["max_completion_tokens"]), ("high", "flex", 5))
        self.assertIn("prompt_cache_key", made)
        made = OPENROUTER_COMPLETIONS.payload(chat(), model="openai/gpt-6-luna", effort=Effort.MAX, max_tokens=5, cache=True)
        self.assertEqual((made["reasoning"], made["max_tokens"]), ({"effort": "max"}, 5))
        self.assertEqual(made["messages"][-1]["content"],
                         [{"type": "text", "text": "again", "cache_control": {"type": "ephemeral"}}])
        self.assertEqual(OPENROUTER_RESPONSES.payload(chat(), model="m", effort=Effort.LOW)["reasoning"], {"effort": "low"})

    def test_codex_always_streams_never_stores_and_takes_its_own_tiers(self):
        made = CODEX_RESPONSES.payload(chat(), model="gpt-6.2-sol", effort=Effort.LOW, tier=Tier.ULTRAFAST)
        self.assertEqual((made["stream"], made["store"], made["service_tier"], made["instructions"]),
                         (True, False, "ultrafast", "Be brief."))
        with self.assertRaises(Unsupported) as error:
            CODEX_RESPONSES.check(model="gpt-6-luna", tier=Tier.FLEX)
        self.assertEqual(str(error.exception), "Codex subscription does not take tier=FLEX. It takes PRIORITY or ULTRAFAST.")
        with self.assertRaisesRegex(Unsupported, "Codex subscription does not keep conversations. Leave store= and previous= out"):
            CODEX_RESPONSES.check(model="gpt-6-luna", store=True)

    def test_a_cache_mark_on_a_turn_becomes_that_protocols_cache_point(self):
        talk = chat()
        talk.turns[0].cache = True
        self.assertEqual(ANTHROPIC_MESSAGES.payload(talk, model="m")["messages"][0]["content"],
                         [{"type": "text", "text": "hello", "cache_control": {"type": "ephemeral"}}])
        made = OPENAI_RESPONSES.payload(talk, model="m")
        self.assertEqual(made["input"][0]["content"][0]["prompt_cache_breakpoint"], {"mode": "explicit"})
        self.assertEqual(made["prompt_cache_options"], {"mode": "explicit"})
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            self.assertNotIn("prompt_cache_options", CODEX_RESPONSES.payload(talk, model="m"))  # It refuses them.
        self.assertIn("Codex subscription cannot cache up to a chosen turn", errors.getvalue())
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            made = OPENAI_COMPLETIONS.payload(talk, model="m")
        self.assertEqual(made["messages"][1], {"role": "user", "content": "hello"})
        self.assertEqual(errors.getvalue(), "gruve.post: OpenAI API (chat) cannot cache up to a chosen turn. The cache "
                         "marks on turns were left out. cache=True still asks it to cache the whole prefix.\n")
        self.assertTrue(talk.turns[0].cache)  # Building a request never changes the conversation.

    def test_a_system_turn_in_the_middle_is_sent_where_it_stands(self):
        talk = chat()
        talk.append_system("Answer in French.")
        self.assertEqual(ANTHROPIC_MESSAGES.payload(talk, model="m")["messages"][-1], {"role": "system", "content": "Answer in French."})
        self.assertEqual(OPENAI_COMPLETIONS.payload(talk, model="m")["messages"][-1], {"role": "system", "content": "Answer in French."})
        self.assertEqual(CODEX_RESPONSES.payload(talk, model="m")["input"][-1],
                         {"role": "system", "content": [{"type": "input_text", "text": "Answer in French."}]})

    def test_an_endpoint_that_cannot_carry_it_moves_it_and_says_so_once(self):
        strict = OpenAIEndpoint("Strict server", "http://localhost:1/v1/chat/completions",
                                protocol=Protocol.CHAT_COMPLETIONS, signin=Anonymous())
        strict.system_turns = False
        talk = chat()
        talk.append_system("Answer in French.")
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            made = strict.payload(talk, model="m")
        self.assertEqual(made["messages"][0], {"role": "system", "content": "Be brief.\n\nAnswer in French."})
        self.assertEqual([m["role"] for m in made["messages"]], ["system", "user", "assistant", "user"])
        self.assertEqual(errors.getvalue(), "gruve.post: Strict server takes no system turn in the middle. "
                                            "1 of them moved into the system prompt.\n")

    def test_body_adds_replaces_and_removes_top_level_fields(self):
        made = ANTHROPIC_MESSAGES.payload(chat(), model="m", effort=Effort.LOW,
                                 body={"speed": "fast", "max_tokens": 45, "output_config": None})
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
                         "Anthropic API: claude-opus-5-5 does not take thinking=DISABLED. It takes ADAPTIVE.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-opus-4-6", effort=Effort.XHIGH),
                         "Anthropic API: claude-opus-4-6 does not take effort=XHIGH. It takes LOW, MEDIUM, HIGH or MAX.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-4-5", effort=Effort.LOW),
                         "Anthropic API: claude-haiku-4-5 takes no effort setting. Leave effort= out.")
        ANTHROPIC_MESSAGES.check(model="claude-haiku-5-5", thinking=Thinking.DISABLED, effort=Effort.LOW)
        ANTHROPIC_MESSAGES.check(model="claude-from-next-year", thinking=Thinking.DISABLED)  # Unknown is allowed.

    def test_the_endpoint_rules_out_what_its_protocol_does_not_have(self):
        self.assertEqual(self.refused(OPENAI_RESPONSES, model="gpt-6-luna", thinking=Thinking.ADAPTIVE),
                         "OpenAI API takes no thinking setting. Leave thinking= out. Use effort= for reasoning.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", tier=Tier.PRIORITY),
                         "Anthropic API does not take tier=PRIORITY. It takes AUTO or STANDARD_ONLY.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", effort=Effort.NONE),
                         "Anthropic API does not take effort=NONE. It takes LOW, MEDIUM, HIGH, XHIGH or MAX.")
        self.assertEqual(self.refused(OPENROUTER_COMPLETIONS, model="openai/gpt-6-luna", tier=Tier.PRIORITY),
                         "OpenRouter takes no tier setting. Leave tier= out.")
        self.assertEqual(self.refused(ANTHROPIC_MESSAGES, model="claude-haiku-5-5", previous="x"),
                         "Anthropic API does not keep conversations. Leave store= and previous= out and send the turns.")
        self.assertEqual(self.refused(OPENAI_RESPONSES, model="gpt-6-luna", previous="resp_1"),
                         "OpenAI API: previous= continues a stored conversation, so pass store=True with it, "
                         "as on the request that returned that id.")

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
        models = ["claude-haiku-5-5", "gpt-6-luna", "gpt-6-luna", "gpt-6-luna", "openai/gpt-6-luna", "openai/gpt-6-luna"]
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
        self.assertEqual(ANTHROPIC_MESSAGES.read(messages).usage, Usage(1532, 137, 1000, 500, 131))
        responses = {"id": "r", "status": "completed", "output": [
            {"type": "reasoning", "content": []},
            {"type": "message", "content": [{"type": "output_text", "text": "ok"}]}], "usage": {
                "input_tokens": 34, "input_tokens_details": {"cached_tokens": 20, "cache_write_tokens": 4},
                "output_tokens": 35, "output_tokens_details": {"reasoning_tokens": 28}}}
        self.assertEqual(OPENAI_RESPONSES.read(responses).usage, Usage(34, 35, 20, 4, 28))
        chat_reply = {"id": "c", "choices": [{"finish_reason": "stop", "message": {"content": "ok", "refusal": None}}],
                      "usage": {"prompt_tokens": 15, "completion_tokens": 4, "prompt_tokens_details": {"cached_tokens": 3},
                                "completion_tokens_details": {"reasoning_tokens": 1}}}
        self.assertEqual(OPENAI_COMPLETIONS.read(chat_reply).usage, Usage(15, 4, 3, 0, 1))

    async def test_the_raw_request_is_one_line_away(self):
        with StandIn(answer="fast answer") as provider:
            body = ANTHROPIC_MESSAGES.payload(chat(), model="claude-opus-5-5")
            body["speed"] = "fast"
            raw = await ANTHROPIC_MESSAGES.post(body, headers={"anthropic-beta": "fast-mode-2026-02-01"})
            reply = ANTHROPIC_MESSAGES.read(raw)
        self.assertEqual(reply.text, "fast answer")
        sent = provider.requests[0]
        self.assertEqual((sent.body, sent.headers["anthropic-beta"]), (body, "fast-mode-2026-02-01"))
        with StandIn() as provider:
            await OPENAI_RESPONSES.post({"anything": ["I", "like"]})  # Nothing is added and nothing is checked.
        self.assertEqual(provider.requests[0].body, {"anything": ["I", "like"]})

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
        self.assertEqual(str(error.exception), "Anthropic API refused the request (HTTP 400). It said: "
                                               "thinking.type.disabled is not supported for this model")

    async def test_an_unfinished_answer_says_how_it_stopped(self):
        cut = {"id": "m", "stop_reason": "max_tokens", "content": [{"type": "text", "text": "half"}]}
        with self.assertRaisesRegex(Incomplete, r"stopped early \(stop_reason=max_tokens\). Raise max_tokens=."):
            ANTHROPIC_MESSAGES.read(cut)
        with self.assertRaisesRegex(Incomplete, r"OpenAI API: the answer stopped early \(max_output_tokens\)"):
            OPENAI_RESPONSES.read({"status": "incomplete", "incomplete_details": {"reason": "max_output_tokens"}, "output": []})
        with self.assertRaisesRegex(Incomplete, r"finish_reason=length"):
            OPENAI_COMPLETIONS.read({"choices": [{"finish_reason": "length", "message": {"content": "ha"}}]})
        with self.assertRaisesRegex(Incomplete, "the answer has no text"):
            ANTHROPIC_MESSAGES.read({"stop_reason": "end_turn", "content": []})
        with self.assertRaisesRegex(Unreachable, "not the JSON this protocol uses"):
            OPENAI_COMPLETIONS.read({"surprise": True})

    async def test_a_stream_without_its_final_text_is_assembled_from_the_pieces(self):
        events = [{"type": "response.output_text.delta", "delta": "he"}, {"type": "response.output_text.delta", "delta": "y"},
                  {"type": "response.completed", "response": {"id": "r", "status": "completed", "output": []}}]
        raw = "".join(f"data: {json.dumps(e)}\r\n\r\n" for e in events).encode()

        async def exchange(url, headers, body):
            return 200, "text/event-stream", raw
        with StandIn(), patch.object(endpoints, "_exchange", exchange):
            reply = await CODEX_RESPONSES.send(chat(), model="gpt-6-luna")
        self.assertEqual(reply.text, "hey")

        async def failing(url, headers, body):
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

        async def exchange(url, headers, body):
            if headers["authorization"] == "Bearer old":
                return 401, "application/json", b'{"detail":"expired"}'
            return 200, "application/json", b'{"ok":true}'
        mine = OpenAIEndpoint("Mine", "https://example.test/v1/responses", signin=Counting(("x",), cache=True))
        with patch.object(endpoints, "_exchange", exchange):
            self.assertEqual(await mine.post({}), {"ok": True})
        self.assertEqual(calls, [False, True])

    async def test_your_own_endpoint_is_one_call(self):
        local = OpenAIEndpoint("My server", "http://localhost:8080/v1/chat/completions",
                               protocol=Protocol.CHAT_COMPLETIONS, signin=Anonymous())
        self.assertEqual(str(local), "My server: POST http://localhost:8080/v1/chat/completions · "
                                     "Chat completions protocol · paid by no sign-in")
        self.assertIsInstance(local, OpenAIEndpoint)
        with StandIn(answer="local") as provider:
            reply = await local.send(chat(), model="llama")
        self.assertEqual((reply.text, provider.requests[0].url, "authorization" in provider.requests[0].headers),
                         ("local", "http://localhost:8080/v1/chat/completions", False))
        with self.assertRaisesRegex(ValueError, "speaks Protocol.RESPONSES or Protocol.CHAT_COMPLETIONS"):
            OpenAIEndpoint("X", "https://x.test/v1/messages", protocol=Protocol.MESSAGES)

        class Mine(OpenAIEndpoint):
            tiers = ()
        self.assertEqual(Mine("M", "https://x.test/v1/responses").protocol, Protocol.RESPONSES)
