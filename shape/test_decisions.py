import json
import os
import tempfile
import unittest
from unittest.mock import patch

from . import decisions
from ..core.signin import keys


class DecisionsTest(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        config = patch.dict(os.environ, XDG_CONFIG_HOME=root.name)
        config.start()
        self.addCleanup(config.stop)
        for provider in ("openrouter", "openai"):
            keys._store(provider, f"synthetic-{provider}".encode())
        https = patch("gruve.shape.decisions.http.client.HTTPSConnection")
        self.https = https.start()
        self.addCleanup(https.stop)
        self.connection = self.https.return_value
        self.response = self.connection.getresponse.return_value
        self.response.status = 200

    def decide(self, provider, answers):
        self.response.read.return_value = json.dumps({"answers": answers}).encode()
        return decisions.decide(provider, "Which action?", "Höher", ["go_up", "none"])

    def assert_request(self, provider, host, path, payload):
        self.https.assert_called_once_with(host, timeout=10)
        self.connection.request.assert_called_once()
        method, target, body, headers = self.connection.request.call_args.args
        self.assertEqual((method, target), ("POST", path))
        self.assertEqual(headers["Authorization"], f"Bearer synthetic-{provider}")
        self.assertEqual(headers["Content-Type"], "application/json")
        self.assertEqual(json.loads(body), payload)
        self.connection.close.assert_called_once()

    def test_luna_decisions_not_responses(self):
        answer = {"name": "intent", "type": "choice", "choice": "go_up"}
        self.assertEqual(self.decide("openai", [answer]), "go_up")
        self.assert_request("openai", "api.openai.com", "/v1/decisions", {
            "model": "gpt-6-luna", "input": "Höher",
            "questions": [{"name": "intent", "type": "choice", "instructions": "Which action?",
                           "choices": [{"value": "go_up"}, {"value": "none"}]}],
        })

    def test_jev_decisions(self):
        answer = {"type": "choice", "choice": "none"}
        self.assertEqual(self.decide("openrouter", {"intent": answer}), "none")
        self.assert_request("openrouter", "openrouter.ai", "/api/v1/decisions", {
            "model": "typesafe/jev-1.16", "state": "Höher",
            "questions": {"intent": {"type": "choice", "instructions": "Which action?",
                                     "criteria": {"go_up": None, "none": None}}},
        })

    def test_no_guessing_or_rewriting_the_answer(self):
        valid = {"name": "intent", "type": "choice", "choice": "go_up"}
        for provider, answers in (
            ("openai", [valid, valid]), ("openai", []), ("openai", {"intent": valid}),
            ("openai", [{**valid, "type": "refusal"}]), ("openai", [{**valid, "name": "other"}]),
            ("openrouter", {"other": valid}), ("openrouter", {"intent": valid, "other": valid}),
            ("openrouter", {"intent": {**valid, "choice": " go_up"}}),
            ("openrouter", {"intent": {**valid, "choice": True}}),
            ("openrouter", {"intent": {"type": "choice", "probabilities": {"go_up": 1}}}),
        ):
            with self.subTest(provider=provider, answers=answers), self.assertRaises(RuntimeError):
                self.decide(provider, answers)

    def test_reject_bad_options_and_providers_before_network(self):
        for options in ([], ["one"], ["a", "a"], ["a", " "], ["a", 1], list(map(str, range(256)))):
            with self.subTest(options=options), self.assertRaises(RuntimeError):
                decisions.decide("openai", "choose", "text", options)
        with self.assertRaises(RuntimeError):
            self.decide("other", [])
        self.https.assert_not_called()

    def test_http_failure_is_sanitized_and_never_replayed(self):
        self.response.status = 429
        with self.assertRaisesRegex(RuntimeError, "^openrouter Decisions HTTP 429$"):
            self.decide("openrouter", {})
        self.response.read.assert_not_called()
        self.connection.request.assert_called_once()
        self.connection.close.assert_called_once()

    def test_bad_json_and_transport_failures_are_sanitized(self):
        self.response.read.return_value = b"private-response"
        with self.assertRaisesRegex(RuntimeError, "^openai Decisions invalid response$"):
            decisions.decide("openai", "choose", "text", ["a", "b"])
        self.connection.getresponse.side_effect = OSError("private-error")
        with self.assertRaisesRegex(RuntimeError, "^openai Decisions request failed$"):
            self.decide("openai", [])
        self.assertEqual(self.connection.close.call_count, 2)
