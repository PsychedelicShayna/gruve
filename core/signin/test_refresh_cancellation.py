"""Only fake credentials: kill callers after upstream consumes a refresh token."""
import fcntl
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

from . import load, locked_store, save
from .test_xai_wire import isolated_transport
from .xai import access_token
from ..process import Started


class RefreshCancellationTests(unittest.TestCase):
    def exercise_cancellation(self, process_group):
        consumed = threading.Event()
        release = threading.Event()
        requests = []
        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                requests.append(self.rfile.read(int(self.headers["Content-Length"])))
                consumed.set()  # The old fake refresh token is now consumed upstream.
                release.wait(timeout=60)
                payload = json.dumps({"access_token": "fake-rotated-access", "refresh_token": "fake-rotated-refresh", "expires_in": 3600}).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            def log_message(self, *args):
                pass
        server = HTTPServer(("127.0.0.1", 0), Handler)
        server.timeout = 30
        server_thread = threading.Thread(target=server.handle_request, daemon=True)
        server_thread.start()
        callers = []
        try:
            with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {"XDG_DATA_HOME": directory}):
                os.environ.pop("BNUUY_VOICE_ACCESS_TOKEN_FILE", None)
                os.environ["PYTHONPATH"] = isolated_transport(directory, server.server_port)
                with locked_store() as path:
                    save(path, {"access_token": "fake-expired", "refresh_token": "fake-consumed-refresh", "client_id": "fake-client", "expires_at": 0})
                command = [sys.executable, "-c", "from gruve.core.signin.xai import access_token; access_token()"]
                try:
                    caller = subprocess.Popen(command, start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    callers.append(caller)
                    self.assertTrue(consumed.wait(timeout=30), "Detached worker did not reach fake upstream")
                    survivor = subprocess.Popen(command, start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                    callers.append(survivor)
                    if process_group:
                        Started(caller.pid).send_group(signal.SIGKILL)
                    else:
                        caller.kill()  # subprocess.run(timeout=...) kills this caller only.
                    caller.wait(timeout=3)
                    release.set()
                    self.assertEqual(survivor.wait(timeout=30), 0)
                    with locked_store(timeout=30) as path:
                        persisted = load(path)
                    self.assertEqual(persisted["refresh_token"], "fake-rotated-refresh")
                    self.assertEqual(access_token(), "fake-rotated-access")
                    self.assertEqual(len(requests), 1, "Concurrent caller must not rotate the chain again")
                    self.assertIn(b"refresh_token=fake-consumed-refresh", requests[0])
                finally:
                    release.set()
                    for process in callers:
                        if process.poll() is None:
                            Started(process.pid).send_group(signal.SIGKILL)
                            process.wait(timeout=3)
                    server_thread.join(timeout=5)
                    # Do not delete the fixture store while its surviving helper saves.
                    guard = Path(directory) / "bnuuy-stt/refresh-worker.lock"
                    if guard.exists():
                        fd = os.open(guard, os.O_RDWR)
                        try:
                            deadline = time.monotonic() + 8
                            while True:
                                try:
                                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                                    break
                                except BlockingIOError:
                                    if time.monotonic() >= deadline:
                                        self.fail("Detached fixture worker failed to settle")
                                    time.sleep(0.05)
                        finally:
                            os.close(fd)
        finally:
            release.set()
            server_thread.join(timeout=5)
            server.server_close()

    def test_discovery_caller_timeout_does_not_lose_rotation(self):
        self.exercise_cancellation(process_group=False)

    def test_synthesis_process_group_kill_does_not_lose_rotation(self):
        self.exercise_cancellation(process_group=True)


if __name__ == "__main__":
    unittest.main()
