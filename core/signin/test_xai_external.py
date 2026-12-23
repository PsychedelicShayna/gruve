"""The opt-in bearer override must never rotate somebody else's token chain."""
import base64
import json
import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

from . import xai


class ExternalBearerTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.source = Path(self.temp.name) / "external.json"
        self.app_data = Path(self.temp.name) / "app-data"
        self.environment = patch.dict(os.environ, {
            "BNUUY_VOICE_ACCESS_TOKEN_FILE": str(self.source),
            "XDG_DATA_HOME": str(self.app_data),
            "XDG_CONFIG_HOME": self.temp.name,
        })
        self.environment.start()
        self.addCleanup(self.environment.stop)

    def configure(self, text):
        config = Path(self.temp.name) / "bnuuy-stt/config.toml"
        config.parent.mkdir()
        config.write_text(text)

    def test_signing_in_needs_a_configured_client(self):
        with patch.object(xai, "form_post", side_effect=AssertionError("No network allowed")), \
                self.assertRaisesRegex(RuntimeError, "client_id"):
            xai.login()
        self.configure('[xai]\nclient_id = "fake-client"\n')
        self.assertEqual(xai.application(), ("fake-client", xai.SCOPE))

    def test_selected_record_of_the_configured_client_never_refreshes_or_writes(self):
        self.configure('[xai]\nclient_id = "fake-client"\n')
        self.source.write_text(json.dumps({"https://auth.x.ai::fake-client": {
            "key": "fake-bearer", "refresh_token": "must-not-use", "expires_at": "2099-01-01T00:00:00Z",
        }}))
        original = self.source.read_bytes()
        with patch.object(xai, "form_post", side_effect=AssertionError("No network allowed")), patch.object(xai, "locked_store", side_effect=AssertionError("No app store access allowed")):
            self.assertEqual(xai.access_token(), "fake-bearer")
        self.assertEqual(self.source.read_bytes(), original)
        self.assertFalse(self.app_data.exists())

    def test_invalid_or_expired_selection_never_falls_back(self):
        expired_payload = base64.urlsafe_b64encode(json.dumps({"exp": time.time() - 1}).encode()).decode().rstrip("=")
        cases = [
            {"access_token": "fake-bearer", "expires_at": 1},
            {"access_token": f"header.{expired_payload}.signature"},
            {"access_token": "fake-bearer", "expires_at": "not-a-date"},
            {"unrelated-account": {"access_token": "must-not-find"}},
        ]
        with patch.object(xai, "form_post", side_effect=AssertionError("No network allowed")), patch.object(xai, "locked_store", side_effect=AssertionError("No fallback allowed")):
            for record in cases:
                with self.subTest(record=record):
                    self.source.write_text(json.dumps(record))
                    original = self.source.read_bytes()
                    with self.assertRaises(RuntimeError):
                        xai.access_token()
                    self.assertEqual(self.source.read_bytes(), original)
            self.source.unlink()
            with self.assertRaises(RuntimeError):
                xai.access_token()
        self.assertFalse(self.app_data.exists())

    def test_unset_override_uses_independent_store(self):
        os.environ.pop("BNUUY_VOICE_ACCESS_TOKEN_FILE")
        with xai.locked_store() as path:
            xai.save(path, {"access_token": "own-token", "expires_at": time.time() + 3600})
        self.assertEqual(xai.access_token(), "own-token")


if __name__ == "__main__":
    unittest.main()
