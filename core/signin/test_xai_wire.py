"""Exercise actual HTTP negotiation with fake credentials and a loopback server."""
import gzip
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch

from . import load, locked_store, save
from . import xai


def isolated_transport(directory: str, port: int) -> str:
    """Patch only the child interpreter's HTTPS constructor to loopback HTTP."""
    fixture = Path(directory) / "transport"
    fixture.mkdir()
    (fixture / "sitecustomize.py").write_text(
        "import http.client\n"
        "def local_connection(host, **options):\n"
        "    assert host == 'auth.x.ai'\n"
        f"    return http.client.HTTPConnection('127.0.0.1', {port}, **options)\n"
        "http.client.HTTPSConnection = local_connection\n"
    )
    return os.pathsep.join((str(fixture), str(Path(__file__).resolve().parents[1] / "python")))


class RefreshWireTests(unittest.TestCase):
    def exercise(self, status, body):
        observed = {}
        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                observed["encoding"] = self.headers.get("Accept-Encoding")
                observed["path"] = self.path
                observed["form"] = self.rfile.read(int(self.headers["Content-Length"]))
                compressed = "gzip" in self.headers.get("Accept-Encoding", "")
                payload = gzip.compress(body) if compressed else body
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                if compressed:
                    self.send_header("Content-Encoding", "gzip")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            def log_message(self, *args):
                pass
        server = HTTPServer(("127.0.0.1", 0), Handler)
        server.timeout = 30
        thread = threading.Thread(target=server.handle_request, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {"XDG_DATA_HOME": directory}):
                os.environ.pop("BNUUY_VOICE_ACCESS_TOKEN_FILE", None)
                os.environ["PYTHONPATH"] = isolated_transport(directory, server.server_port)
                with locked_store() as path:
                    save(path, {"access_token": "fake-expired", "refresh_token": "fake-old-refresh", "client_id": "fake-client", "expires_at": 0})
                returned, error = None, None
                try:
                    returned = xai.access_token()
                except xai.OAuthError as failure:
                    error = failure
                with locked_store() as path:
                    persisted = load(path)
                return returned, error, persisted, observed
        finally:
            thread.join(timeout=3)
            server.server_close()

    def test_identity_negotiation_preserves_rotated_refresh(self):
        returned, error, persisted, observed = self.exercise(200, json.dumps({"access_token": "fake-new-access", "refresh_token": "fake-new-refresh", "expires_in": 3600}).encode())
        self.assertIsNone(error)
        self.assertEqual(observed["encoding"], "identity")
        self.assertEqual(observed["path"], "/oauth2/token")
        self.assertIn(b"grant_type=refresh_token", observed["form"])
        self.assertIn(b"client_id=fake-client", observed["form"])
        self.assertEqual(returned, "fake-new-access")
        self.assertEqual(persisted["access_token"], returned)
        self.assertEqual(persisted["refresh_token"], "fake-new-refresh")

    def test_malformed_success_is_explicit_and_preserves_chain(self):
        returned, error, persisted, _ = self.exercise(200, b"malformed fake-secret-response")
        self.assertIsNone(returned)
        self.assertEqual((error.status, error.code), (200, "invalid_response"))
        self.assertNotIn("fake-secret-response", str(error))
        self.assertEqual(persisted["refresh_token"], "fake-old-refresh")
        self.assertFalse(persisted.get("quarantined"))

    def test_malformed_rate_limit_is_not_terminal_enrollment_failure(self):
        returned, error, persisted, _ = self.exercise(429, b"upstream throttled non-JSON")
        self.assertIsNone(returned)
        self.assertEqual((error.status, error.code), (429, "invalid_response"))
        self.assertEqual(persisted["refresh_token"], "fake-old-refresh")
        self.assertFalse(persisted.get("quarantined"))


if __name__ == "__main__":
    unittest.main()
