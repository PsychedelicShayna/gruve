"""No network or real credentials. The replies below have the shape each provider sent on 2026-12-31."""
import json
import os
from pathlib import Path
import stat
import tempfile
import unittest
from unittest.mock import patch

from . import catalog
from .catalog import Entry, Unavailable


def supported(*names, others=()):
    return {**{name: dict(supported=True) for name in names}, **{name: dict(supported=False) for name in others}}


ANTHROPIC = [
    dict(type="model", id="claude-haiku-4-5-20251001", display_name="Claude Haiku 4.5", created_at="2025-10-15T00:00:00Z",
         line="haiku", lifecycle="active", capabilities=dict(
             effort=dict(supported=False, **supported(others=("low", "max"))),
             thinking=dict(supported=True, types=supported("enabled", "disabled", others=("adaptive",))))),
    dict(type="model", id="claude-opus-5-5", display_name="Claude Opus 5.5", created_at="2026-09-21T16:24:00Z",
         line="opus", lifecycle="active", capabilities=dict(
             effort=dict(supported=True, **supported("low", "medium", "high", "xhigh", "max")),
             thinking=dict(supported=True, types=supported("adaptive", others=("enabled", "disabled"))))),
    dict(type="model", id="claude-haiku-5-5", display_name="Claude Haiku 5.5", created_at="2026-10-07T18:00:00Z",
         capabilities=dict(effort=dict(supported=True, **supported("low", "high")),
                           thinking=dict(supported=True, types=supported("adaptive", "disabled")))),
]
OPENAI = [
    dict(id="text-embedding-3-small", object="model", created=1705948997, owned_by="system", shutdown_date=None),
    dict(id="gpt-6.3-astra", object="model", created=1796595975, owned_by="system", shutdown_date=None),
]
OPENROUTER = [
    dict(id="openai/gpt-6-luna", name="OpenAI: GPT-6 Luna", created=1790100786,
         architecture=dict(output_modalities=["text"]), endpoints=["/api/v1/chat/completions", "/api/v1/responses"],
         reasoning=dict(mandatory=False, supported_efforts=["max", "low", "none"])),
    dict(id="openai/gpt-6.3-astra:batch", name="Batch", created=1796595975,
         architecture=dict(output_modalities=["text"]), endpoints=["/api/v1/batches"]),
    dict(id="example/painter", name="Painter", created=1796595976,
         architecture=dict(output_modalities=["image"]), endpoints=["/api/v1/chat/completions"]),
    dict(id="example/plain", name="Plain", created=1796595977),
]


class Catalogue(unittest.TestCase):
    def setUp(self):
        self.cache = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, XDG_CACHE_HOME=str(self.cache)))
        self.key = self.enterContext(patch("gruve.core.signin.keys.load_key", return_value="secret-key"))
        self.fetch = self.enterContext(patch.object(catalog, "_fetch", return_value=ANTHROPIC))

    def test_anthropic_capabilities_are_saved_newest_first_and_read_without_a_request(self):
        fresh = catalog.refresh("anthropic")
        self.fetch.assert_called_once_with("anthropic", "secret-key")
        self.fetch.reset_mock()
        self.key.reset_mock()
        listed = catalog.models("anthropic")
        self.assertEqual(listed, fresh)
        self.assertEqual([e.id for e in listed], ["claude-haiku-5-5", "claude-opus-5-5", "claude-haiku-4-5-20251001"])
        opus = catalog.find("anthropic", "claude-opus-5-5")
        self.assertEqual((opus.name, opus.efforts, opus.thinking),
                         ("Claude Opus 5.5", ("low", "medium", "high", "xhigh", "max"), ("adaptive",)))
        self.assertEqual(catalog.find("anthropic", "claude-haiku-5-5").thinking, ("adaptive", "disabled"))
        old = catalog.find("anthropic", "claude-haiku-4-5")  # A short name finds its dated snapshot.
        self.assertEqual((old.id, old.efforts, old.thinking), ("claude-haiku-4-5-20251001", (), ("enabled", "disabled")))
        self.assertIsNone(catalog.find("anthropic", "claude-haiku"))
        self.assertIsNone(catalog.find("anthropic", ""))
        self.fetch.assert_not_called()
        self.key.assert_not_called()

    def test_the_saved_file_is_private_and_holds_no_key(self):
        catalog.refresh("anthropic")
        path = self.cache / "gruve" / "models" / "anthropic.json"
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        self.assertNotIn("secret-key", path.read_text())
        self.assertEqual([p.name for p in path.parent.iterdir()], ["anthropic.json"])
        self.assertIsInstance(catalog.saved("anthropic")[1], float)

    def test_openai_says_nothing_about_a_model_so_nothing_is_left_out_or_claimed(self):
        self.fetch.return_value = OPENAI
        self.assertEqual(catalog.refresh("openai"), [
            Entry("gpt-6.3-astra", "gpt-6.3-astra", 1796595975), Entry("text-embedding-3-small", "text-embedding-3-small", 1705948997)])
        self.assertEqual(catalog.models("openai")[0].efforts, None)

    def test_openrouter_keeps_what_answers_with_text_by_its_own_fields(self):
        self.fetch.return_value = OPENROUTER
        listed = catalog.refresh("openrouter")
        self.assertEqual([e.id for e in listed], ["example/plain", "openai/gpt-6-luna"])
        self.assertEqual((listed[0].efforts, listed[1].efforts), (None, ("max", "low", "none")))

    def test_a_missing_or_damaged_file_is_an_empty_list(self):
        self.assertEqual(catalog.saved("anthropic"), ([], None))
        path = self.cache / "gruve" / "models" / "anthropic.json"
        path.parent.mkdir(parents=True)
        for text in ("", "[]", "{", json.dumps(dict(fetched="x", models=[])), json.dumps(dict(fetched=1, models=[{}])),
                     json.dumps(dict(fetched=1, models=[dict(id="", name="x", created=None, efforts=None, thinking=None)]))):
            path.write_text(text)
            self.assertEqual(catalog.models("anthropic"), [], text)
            self.assertIsNone(catalog.find("anthropic", "claude-opus-5-5"))

    def test_a_failed_refresh_says_why_and_keeps_the_saved_list(self):
        catalog.refresh("anthropic")
        before = catalog.saved("anthropic")
        self.fetch.side_effect = Unavailable("Anthropic could not be reached")
        with self.assertRaisesRegex(Unavailable, "could not be reached"):
            catalog.refresh("anthropic")
        self.fetch.side_effect = None
        for reply in ([], [dict(id=7)], ["text"]):
            self.fetch.return_value = reply
            with self.assertRaisesRegex(Unavailable, "usable list"):
                catalog.refresh("anthropic")
        self.assertEqual(catalog.saved("anthropic"), before)
        self.fetch.reset_mock()
        self.key.side_effect = RuntimeError("anthropic key unavailable; run a command")
        with self.assertRaises(Unavailable) as raised:
            catalog.refresh("anthropic")
        self.assertEqual((str(raised.exception), raised.exception.advice),
                         ("No Anthropic key is saved", "Add one with: gruve keys set anthropic"))
        self.fetch.assert_not_called()
        with self.assertRaises(Unavailable):
            catalog.refresh("elsewhere")


class Wire(unittest.TestCase):
    """The request itself, against a local stand-in for the HTTP client."""

    def reply(self, status, body):
        class Reply:
            status_code = status

            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def iter_bytes(self):
                yield body if isinstance(body, bytes) else json.dumps(body).encode()
        return Reply()

    def client(self, *replies):
        test, replies, self.asked = self, list(replies), []

        class Client:
            def __init__(self, **options):
                test.options = options

            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def stream(self, method, url, headers):
                test.asked.append((method, url, headers))
                reply = replies.pop(0)
                if isinstance(reply, Exception):
                    raise reply
                return reply
        return patch("httpx.Client", Client)

    def test_anthropic_follows_pages_and_sends_only_the_key(self):
        pages = (self.reply(200, dict(data=ANTHROPIC[:1], has_more=True, last_id="a b")),
                 self.reply(200, dict(data=ANTHROPIC[1:], has_more=False, last_id="z")))
        with self.client(*pages):
            self.assertEqual(catalog._fetch("anthropic", "k"), ANTHROPIC)
        self.assertEqual([(m, u) for m, u, _ in self.asked], [
            ("GET", "https://api.anthropic.com/v1/models?limit=100"),
            ("GET", "https://api.anthropic.com/v1/models?limit=100&after_id=a%20b")])
        self.assertEqual(self.asked[0][2], {"x-api-key": "k", "anthropic-version": "2023-06-01"})
        self.assertFalse(self.options["trust_env"])
        with self.client(self.reply(200, dict(data=OPENAI, has_more=True, last_id="x"))):
            self.assertEqual(catalog._fetch("openai", "k"), OPENAI)
        self.assertEqual(self.asked, [("GET", "https://api.openai.com/v1/models", {"authorization": "Bearer k"})])

    def test_each_failure_has_a_plain_reason_without_the_key(self):
        import httpx
        for reply, reason in ((self.reply(401, {}), "OpenRouter did not accept the saved key"),
                              (self.reply(500, b"<html>"), "OpenRouter did not send its list"),
                              (self.reply(200, b"<html>"), "OpenRouter did not send a usable list"),
                              (self.reply(200, dict(models=[])), "OpenRouter did not send a usable list"),
                              (httpx.ConnectError("no route for key k-secret"), "OpenRouter could not be reached"),
                              (OSError("k-secret"), "OpenRouter could not be reached")):
            with self.client(reply), self.assertRaises(Unavailable) as raised:
                catalog._fetch("openrouter", "k-secret")
            self.assertEqual(str(raised.exception), reason)
            self.assertIsNone(raised.exception.__cause__)


if __name__ == "__main__":
    unittest.main()
