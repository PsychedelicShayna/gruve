"""Failure diagnostics must preserve audio without exposing bearer credentials."""
import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch

from . import compress, xai
from .test_remote import KeptSocket, reply
from .. import retries
from ...hear import recordings


class FailureTests(unittest.TestCase):
    def test_http_error_includes_safe_fields_not_credentials_or_body(self):
        bearer = "short-secret-bearer"
        raw = json.dumps({"error": {"type": "invalid_audio", "code": "bad_format", "message": f"Bad WAV; Bearer {bearer}\n" + "a" * 1000}, "private": "must-not-appear"}).encode()
        with tempfile.TemporaryDirectory() as directory:
            audio = Path(directory) / "audio.wav"
            audio.write_bytes(b"fake-fixture")
            with patch.object(xai.http.client, "HTTPSConnection") as factory:
                response = factory.return_value.getresponse.return_value
                response.status = 400
                response.read.return_value = raw
                with self.assertRaises(RuntimeError) as caught:
                    xai.transcribe(audio, bearer)
        message = str(caught.exception)
        self.assertIn("HTTP 400", message)
        self.assertIn("type=invalid_audio", message)
        self.assertIn("code=bad_format", message)
        self.assertIn("Bad WAV", message)
        self.assertNotIn(bearer, message)
        self.assertNotIn("must-not-appear", message)
        self.assertLessEqual(len(message), 620)
        self.assertEqual(xai.provider_error_detail(b"<html>private diagnostic</html>", bearer), "")

    def test_retries_end_at_the_limit_without_counting_a_pause(self):
        clock = [0.0]
        pauses = [True] * 1000  # Longer than the limit itself.
        with (patch("time.monotonic", side_effect=lambda: clock[0]),
              patch("time.sleep", side_effect=lambda seconds: clock.__setitem__(0, clock[0] + seconds)),
              patch.object(retries, "retry_paused", side_effect=lambda: bool(pauses and pauses.pop())),
              patch.object(xai, "transcribe", side_effect=ValueError("Bearer secret")) as attempt,
              contextlib.redirect_stderr(io.StringIO()),
              self.assertRaisesRegex(RuntimeError, r"^xAI gave up after \d+ attempts: ValueError$")):
            xai.transcribe_with_retry(Path("unused"), "secret", 1)
        retrying = clock[0] - 1000 * retries.RETRY_PAUSE_POLL
        self.assertLessEqual(retrying, retries.RETRY_TIME_LIMIT)
        self.assertGreater(retrying, retries.RETRY_TIME_LIMIT - retries.RETRY_MAX_DELAY)
        self.assertGreater(attempt.call_count, 10)

    def test_upload_is_compressed_and_uses_the_early_connection(self):
        with tempfile.TemporaryDirectory() as directory, contextlib.ExitStack() as cleanup:
            small = Path(directory) / "dictation.flac"
            small.write_bytes(b"fLaC")
            sock = KeptSocket([reply({"text": " hello "}), reply({"text":"again"})])
            with patch.object(xai.http.client.HTTPSConnection, "connect", autospec=True,
                              side_effect=lambda connection: setattr(connection, "sock", sock)) as connect, \
                    patch.object(compress, "flac", return_value=small), \
                    patch.object(xai, "_ready_token"), \
                    patch.object(xai, "access_token", return_value="bearer"):
                cleanup.enter_context(xai.connect())
                text = xai.transcribe_recording(Path("unused.wav"), 17, None, cleanup, "en")
                self.assertEqual(xai.transcribe(small, "bearer"), "again")
            self.assertEqual(text, "hello")
            connect.assert_called_once()
            self.assertEqual(sock.requests(), [b"/v1/stt", b"/v1/stt"])
            self.assertIn(b'filename="recording.flac"\r\nContent-Type: audio/flac\r\n\r\nfLaC\r\n--', sock.sent)

    def test_token_is_readied_while_recording_and_failure_waits_for_the_upload(self):
        asked = threading.Event()

        def expired():
            asked.set()
            raise RuntimeError("xAI enrollment expired")

        # Replaced as a whole: its thread could outlive a patched connect and reach the provider.
        with patch.object(xai.remote.Link, "_open"), \
                patch.object(xai, "access_token", side_effect=expired), contextlib.ExitStack() as cleanup:
            cleanup.enter_context(xai.connect())
            self.assertTrue(asked.wait(10))
            with self.assertRaisesRegex(RuntimeError, "enrollment expired"):
                xai.transcribe_recording(Path("unused.wav"), 17, None, cleanup, "en")

    def test_retained_audio_is_private_and_count_bounded(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {"XDG_STATE_HOME": directory}):
            source = Path(directory) / "source.wav"
            kept = []
            for index in range(4):
                source.write_bytes(bytes([index]) * 100)
                kept.append(recordings.retain_failed_audio(source))
            source.unlink()
            self.assertFalse(kept[0].exists())
            for index, path in enumerate(kept[1:], 1):
                self.assertEqual(path.read_bytes(), bytes([index]) * 100)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
                self.assertEqual(path.parent.stat().st_mode & 0o777, 0o700)
            self.assertEqual(len(list(kept[-1].parent.glob("failed-*.wav"))), 3)

    def test_retention_byte_limit_removes_oldest_audio(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {"XDG_STATE_HOME": directory}):
            source = Path(directory) / "source.wav"
            source.write_bytes(b"new")
            oldest = recordings.retain_failed_audio(source)
            with oldest.open("r+b") as stream:
                stream.truncate(128 * 1024 * 1024)
            latest = recordings.retain_failed_audio(source)
            self.assertFalse(oldest.exists())
            self.assertEqual(latest.read_bytes(), b"new")


if __name__ == "__main__":
    unittest.main()
