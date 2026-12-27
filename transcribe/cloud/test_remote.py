"""Offline fixtures: exercise http.client framing without a network or credentials."""
import contextlib
from email.parser import BytesParser
from email.utils import formatdate
import http.client
import io
import json
from pathlib import Path
import re
import ssl
import tempfile
import threading
import unittest
from unittest.mock import call, patch
import wave

from . import assemblyai, compress, openai, remote, selected, soniox
from .. import retries

KEY = "fixture-secret"
URL = "https://example.invalid/private"


class Socket:
    def __init__(self, response):
        self.response = response
        self.chunks = []
        self.closed = False

    def sendall(self, data):
        self.chunks.append(bytes(data))

    def makefile(self, mode):
        if isinstance(self.response, Exception):
            stream = io.BytesIO()
            stream.readline = lambda *_: self.fail_read()
            return stream
        return io.BytesIO(self.response)

    def fail_read(self):
        raise self.response

    def close(self):
        self.closed = True

    def parse(self):
        request, rest = b"".join(self.chunks).split(b"\r\n", 1)
        headers, body = rest.split(b"\r\n\r\n", 1)
        return request.decode().removesuffix(" HTTP/1.1"), BytesParser().parsebytes(headers), body


def reply(data=None, status=200, after=None):
    body = data if isinstance(data, bytes) else json.dumps(data).encode()
    headers = f"HTTP/1.1 {status} Fixture\r\nContent-Length: {len(body)}\r\n"
    if after is not None:
        headers += f"Retry-After: {after}\r\n"
    return (headers + "\r\n").encode() + body


class ProviderTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.path = self.root / "archive.wav"
        with wave.open(str(self.path), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(b"\0\1" * 70000)
        self.responses = []
        self.sockets = []
        self.stderr = self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.sleep = self.enterContext(patch.object(remote.time, "sleep"))
        self.paused = self.enterContext(patch.object(retries, "retry_paused", return_value=False))
        self.enterContext(patch.object(http.client.HTTPSConnection, "connect", autospec=True,
                                       side_effect=self.connect))
        # Fixtures compare the bytes sent with the WAV; compression has its own tests.
        self.flac = self.enterContext(patch.object(compress, "flac", side_effect=lambda path, cleanup: path))

    def connect(self, connection):
        response = self.responses.pop(0)
        if isinstance(response, (ConnectionRefusedError, ssl.SSLCertVerificationError)):
            raise response
        sock = Socket(response)
        sock.host = connection.host
        sock.timeout = connection.timeout
        self.sockets.append(sock)
        connection.sock = sock

    def tearDown(self):
        self.assertNotIn(KEY, self.stderr.getvalue())
        self.assertNotIn(URL, self.stderr.getvalue())
        self.assertEqual(self.responses, [])
        for sock in self.sockets:
            self.assertTrue(sock.closed)
            request, headers, body = sock.parse()
            self.assertEqual(headers["Host"], sock.host)
            self.assertEqual(headers["Authorization"], KEY if sock.host == assemblyai.HOST else "Bearer " + KEY)
            self.assertEqual(sock.timeout, 4 if request.startswith("DELETE ") else 17)
            if request.startswith("POST "):
                self.assertEqual(int(headers["Content-Length"]), len(body))
            else:
                self.assertEqual(body, b"")

    def requests(self):
        return [sock.parse()[0] for sock in self.sockets]

    def run_provider(self, provider, language="en"):
        with contextlib.ExitStack() as cleanup:
            return provider.transcribe_recording(self.path, 17, KEY, cleanup, language)

    def assert_multipart(self, sock, fields, audio, extension="wav"):
        _, headers, body = sock.parse()
        boundary = headers.get_boundary()
        self.assertEqual(headers.get_content_type(), "multipart/form-data")
        expected = b""
        for name, value in fields.items():
            expected += (f'--{boundary}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n'
                         f'{value}\r\n').encode()
        expected += (f'--{boundary}\r\nContent-Disposition: form-data; name="file"; '
                     f'filename="dictation.{extension}"\r\nContent-Type: audio/{extension}\r\n\r\n').encode()
        self.assertEqual(body, expected + audio + f"\r\n--{boundary}--\r\n".encode())

    def test_assemblyai_retries_get_only_and_deletes_after_delivery(self):
        self.responses = [reply({"upload_url": URL}), reply({"id": "a/b?"}),
                          reply({"error": KEY}, 503, 11), ConnectionResetError(KEY),
                          reply({"status": "queued"}), reply({"status": "completed", "text": " hello "}),
                          reply(b"", 204)]
        with contextlib.ExitStack() as cleanup:
            text = assemblyai.transcribe_recording(self.path, 17, KEY, cleanup, "es")
            self.assertEqual(text, "hello")
            self.assertEqual(self.requests(), ["POST /v2/upload", "POST /v2/transcript"] +
                             ["GET /v2/transcript/a%2Fb%3F"] * 4)
        self.assertEqual(self.requests()[-1], "DELETE /v2/transcript/a%2Fb%3F")
        self.assertEqual(self.sleep.call_args_list, [call(11), call(4), call(0.25)])
        upload, create = self.sockets[:2]
        self.assertEqual(upload.host, "api.assemblyai.com")
        self.assertEqual(upload.parse()[1]["Content-Type"], "application/octet-stream")
        self.assertEqual(upload.parse()[2], self.path.read_bytes())
        self.assertLessEqual(max(map(len, upload.chunks)), 65536)
        self.assertEqual(create.parse()[1]["Content-Type"], "application/json")
        self.assertEqual(json.loads(create.parse()[2]), {"audio_url": URL,
                         "speech_models": ["assemblyai-stt-3-7"], "language_code": "es"})

    def test_terminal_failure_deletes_and_sanitizes(self):
        self.responses = [reply({"upload_url": URL}), reply({"id": "job"}),
                          reply({"status": "error", "error": KEY}), reply(KEY.encode(), 500), reply({}, 503)]
        with self.assertRaisesRegex(RuntimeError, "^AssemblyAI transcription failed$"):
            self.run_provider(assemblyai, "auto")
        self.assertEqual(json.loads(self.sockets[1].parse()[2]), {"audio_url": URL,
                         "speech_models": ["assemblyai-stt-3-7"], "language_detection": True})
        self.assertEqual(self.requests()[-1], "DELETE /v2/transcript/job")
        self.assertIn("deletion failed", self.stderr.getvalue())

    def test_delete_retries_only_the_same_finished_job_once(self):
        self.paused.return_value = True
        self.responses = [reply({}, 503), reply({}, 404), ConnectionRefusedError(KEY), reply(b"", 204)]
        for job in ("a", "b"):
            remote.delete(assemblyai.HOST, KEY, "/v2/transcript/" + job)
        self.assertEqual(self.requests(), ["DELETE /v2/transcript/a"] * 2 + ["DELETE /v2/transcript/b"])
        self.assertEqual(self.sleep.call_count, 2)
        self.assertEqual(self.stderr.getvalue(), "")
        self.paused.assert_not_called()

    def test_delete_does_not_retry_auth_refusal_tls_or_throttling(self):
        self.responses = [reply({}, 401), ssl.SSLCertVerificationError(KEY), reply({}, 429)]
        for _ in range(3):
            remote.delete(assemblyai.HOST, KEY, "/v2/transcript/job")
        self.assertEqual(self.stderr.getvalue().count("remote deletion failed"), 3)
        self.sleep.assert_not_called()

    def test_soniox_processing_transcript_and_lifo_cleanup(self):
        self.responses = [reply({"id": "f/f"}), reply({"id": "j?"}),
                          reply({"status": "processing"}), reply({"status": "completed"}),
                          reply({"text": "  "}), reply(b"", 404), reply(b"", 204)]
        self.assertEqual(self.run_provider(soniox, "de"), "")
        self.assertEqual(self.requests(), ["POST /v1/files", "POST /v1/transcriptions",
                         "GET /v1/transcriptions/j%3F", "GET /v1/transcriptions/j%3F",
                         "GET /v1/transcriptions/j%3F/transcript", "DELETE /v1/transcriptions/j%3F",
                         "DELETE /v1/files/f%2Ff"])
        self.assertEqual(self.sockets[0].host, "api.soniox.com")
        self.assert_multipart(self.sockets[0], {}, self.path.read_bytes())
        self.assertEqual(json.loads(self.sockets[1].parse()[2]), {"file_id": "f/f",
                         "model": "stt-async-v6", "language_hints": ["de"]})
        self.sleep.assert_called_once_with(0.25)
        self.assertEqual(self.stderr.getvalue(), "")

    def test_ambiguous_submission_never_replays_or_deletes_input(self):
        for response in (TimeoutError(KEY), reply(KEY.encode(), 503), reply(b"", 303), reply({}), reply(b"{")):
            with self.subTest(response=response):
                self.sockets.clear()
                self.responses = [reply({"id": "file"}), response]
                with self.assertRaisesRegex(RuntimeError, "Soniox submission outcome unknown") as error:
                    self.run_provider(soniox, "auto")
                self.assertNotIn(KEY, str(error.exception))
                self.assertEqual(self.requests(), ["POST /v1/files", "POST /v1/transcriptions"])
                self.assertEqual(json.loads(self.sockets[1].parse()[2]),
                                 {"file_id": "file", "model": "stt-async-v6"})

    def test_429_cap_removes_refused_upload_not_pending_job(self):
        self.responses = [reply({"id": "f"})] + [reply(KEY.encode(), 429)] * 3 + [reply(b"", 204)]
        with self.assertRaisesRegex(RuntimeError, "^Soniox capacity or rate limit$"):
            self.run_provider(soniox)
        self.assertEqual(self.requests(), ["POST /v1/files"] + ["POST /v1/transcriptions"] * 3 +
                         ["DELETE /v1/files/f"])
        self.responses = [reply({"id": "f"}), reply({"id": "j"})] + [reply(KEY.encode(), 429)] * 3
        with self.assertRaisesRegex(RuntimeError, "^Soniox capacity or rate limit$"):
            self.run_provider(soniox)
        self.assertEqual(self.requests()[-3:], ["GET /v1/transcriptions/j"] * 3)

    def test_exhausted_quota_is_reported_by_every_provider(self):
        self.responses = [reply(KEY.encode(), 429)] * 3
        with self.assertRaisesRegex(RuntimeError, "^AssemblyAI upload HTTP 429$"):
            self.run_provider(assemblyai)
        self.assertEqual(self.requests(), ["POST /v2/upload"] * 3)

    def test_every_provider_stops_retrying_at_the_limit(self):
        cases = ((assemblyai, "AssemblyAI upload", []), (soniox, "Soniox upload", []),
                 (openai.OpenAIProvider("whisper-1", "en"), "whisper-1: OpenAI submission", []),
                 # A job that was accepted may still finish, so nothing is deleted.
                 (soniox, "Soniox poll", [reply({"id": "f"}), reply({"id": "j"})]),
                 # Without a job, deleting the upload is attempted.
                 (soniox, "Soniox submission", [reply({"id": "f"})]))
        for provider, stage, accepted in cases:
            with self.subTest(stage):
                clock = [0.0]
                pauses = [True] * 1000  # Longer than the limit itself.
                self.paused.side_effect = lambda: bool(pauses and pauses.pop())
                self.sleep.side_effect = lambda seconds: clock.__setitem__(0, clock[0] + seconds)
                self.responses = accepted + [ConnectionRefusedError(KEY)] * 100
                with (patch("time.monotonic", side_effect=lambda: clock[0]),
                      self.assertRaisesRegex(RuntimeError, f"^{stage} gave up retrying: connection failed$")):
                    self.run_provider(provider)
                retrying = clock[0] - 1000 * retries.RETRY_PAUSE_POLL
                self.assertLessEqual(retrying, retries.RETRY_TIME_LIMIT)
                self.assertGreater(retrying, retries.RETRY_TIME_LIMIT - retries.RETRY_MAX_DELAY)
                self.responses = []
        self.assertEqual(self.requests(), ["POST /v1/files", "POST /v1/transcriptions", "POST /v1/files"])
        self.assertEqual(self.stderr.getvalue().count("Soniox remote deletion failed"), 1)

    def test_a_job_that_never_ends_is_given_up(self):
        for host, name, longest in ((soniox.HOST, "Soniox", 0.5), (assemblyai.HOST, "AssemblyAI", 1.5)):
            with self.subTest(name):
                clock = [0.0]
                pauses = [True] * 1000  # Longer than the limit itself.
                self.paused.side_effect = lambda: bool(pauses and pauses.pop())
                self.sleep.side_effect = lambda seconds: clock.__setitem__(0, clock[0] + seconds)
                cleanup = contextlib.ExitStack()
                with (patch("time.monotonic", side_effect=lambda: clock[0]),
                      patch.object(remote, "_attempt", return_value={"status": "processing"}),
                      self.assertRaisesRegex(RuntimeError, f"^{name} still processing after 15 minutes$")):
                    remote.poll(host, KEY, "/job", 17, longest, cleanup, file="/file")
                waited = clock[0] - 1000 * retries.RETRY_PAUSE_POLL
                self.assertLessEqual(waited, retries.RETRY_TIME_LIMIT)
                self.assertGreater(waited, retries.RETRY_TIME_LIMIT - 2)
                # The job may still be running, so neither it nor its input is deleted.
                self.assertFalse(cleanup._exit_callbacks)

    def test_retry_after_is_bounded(self):
        self.responses = [reply({}, 429, 86400), reply({"text": "ok"})]
        self.assertEqual(self.run_provider(openai.OpenAIProvider("whisper-1", "en")), "ok")
        self.assertEqual(self.sleep.call_args_list, [call(retries.RETRY_AFTER_MAX)])

    def test_unknown_status_preserves_input_and_terminal_failure_deletes(self):
        self.responses = [reply({"id": "f"}), reply({"id": "j"}), reply({"status": KEY})]
        with self.assertRaisesRegex(RuntimeError, "^Soniox invalid job status$"):
            self.run_provider(soniox)
        self.responses = [reply({"id": "f"}), reply({"id": "j"}), reply({"status": "failed"}),
                          reply(b"", 204), reply(b"", 204)]
        with self.assertRaisesRegex(RuntimeError, "^Soniox transcription failed$"):
            self.run_provider(soniox)
        self.assertEqual(self.requests()[-2:], ["DELETE /v1/transcriptions/j", "DELETE /v1/files/f"])

    def test_pause_before_presend_retry_and_http_date(self):
        self.paused.side_effect = [True, False, False, False]
        self.responses = [ConnectionRefusedError(KEY), reply({}, 429, formatdate(1000, usegmt=True)),
                          reply({"text": "ok"})]
        with patch.object(remote.time, "time", return_value=990):
            self.assertEqual(self.run_provider(openai.OpenAIProvider("whisper-1", "en")), "ok")
        self.assertEqual(self.sleep.call_args_list, [call(retries.RETRY_PAUSE_POLL), call(2), call(10)])
        self.assertEqual(len(self.sockets), 2)
        self.assertEqual(self.sockets[0].parse()[2], self.sockets[1].parse()[2])

    def test_tls_and_lost_upload_are_terminal(self):
        self.responses = [ssl.SSLCertVerificationError(KEY), ConnectionResetError(KEY)]
        with self.assertRaisesRegex(RuntimeError, "^Soniox upload TLS verification failed$"):
            self.run_provider(soniox)
        with self.assertRaisesRegex(RuntimeError, "^Soniox upload outcome unknown$"):
            self.run_provider(soniox)
        self.assertEqual(self.requests(), ["POST /v1/files"])

    def test_explicit_model_is_the_only_one_requested(self):
        for model in ("universal-2", "universal-3-pro", "universal-3-5-pro"):
            self.responses = [reply({"upload_url": URL}), reply({"id": "j"}),
                              reply({"status": "completed", "text": "hi"}), reply(b"", 204)]
            self.assertEqual(self.run_provider(selected.FileProvider(assemblyai, model, "en")), "hi")
            self.assertEqual(json.loads(self.sockets[-3].parse()[2])["speech_models"], [model])
        self.responses = [reply({"id": "f"}), reply({"id": "j"}), reply({"status": "completed"}),
                          reply({"text": "hi"}), reply(b"", 204), reply(b"", 204)]
        self.assertEqual(self.run_provider(selected.FileProvider(soniox, "stt-async-v5", "en")), "hi")
        self.assertEqual(json.loads(self.sockets[-5].parse()[2])["model"], "stt-async-v5")

    def test_replaced_or_unconfirmed_model_keeps_text_and_names_safe_choices(self):
        self.responses = [reply({"upload_url": URL}), reply({"id": "job"}),
                          reply({"status": "completed", "text": "hello", "speech_model_used": "assemblyai-stt-3-7"}),
                          reply(b"", 204)]
        with contextlib.ExitStack() as cleanup:
            text = assemblyai.transcribe_recording(self.path, 17, KEY, cleanup, "en", model="universal-3-pro")
            self.assertEqual(text, "hello")
            self.assertEqual(cleanup.model_warning, "AssemblyAI used assemblyai-stt-3-7 instead of universal-3-pro")
        for reported, message in (("stt-async-v5", None), ("stt-async-v6", "Soniox used stt-async-v6 instead of stt-async-v5"),
                                  (None, "Soniox did not confirm stt-async-v5"),
                                  (KEY, "Soniox reported a different model for stt-async-v5")):
            self.responses = [reply({"id": "f"}), reply({"id": "j"}),
                              reply({"status": "completed", "model": reported}),
                              reply({"text": "hello"}), reply(b"", 204), reply(b"", 204)]
            with contextlib.ExitStack() as cleanup:
                text = soniox.transcribe_recording(self.path, 17, KEY, cleanup, "en", model="stt-async-v5")
                self.assertEqual(text, "hello")
                self.assertEqual(getattr(cleanup, "model_warning", None), message)

    def test_wrong_provider_or_mode_fails_before_upload(self):
        for module, model in ((soniox, "stt-rt-v6"), (assemblyai, "stt-async-v6")):
            with self.assertRaises(ValueError):
                selected.FileProvider(module, model, "en")
            with contextlib.ExitStack() as cleanup, self.assertRaises(ValueError):
                module.transcribe_recording(self.path, 17, KEY, cleanup, "en", model=model)
        self.assertEqual(self.requests(), [])

    def test_openai_models_and_auto_language(self):
        self.assertEqual(openai.MODEL_KEYS, ("gpt-transcribe", "gpt-4o-mini-transcribe",
                                            "gpt-4o-transcribe", "whisper-1", "gpt-4o-transcribe-diarize"))
        for model, language in zip(openai.MODEL_KEYS, ("en", "es", "de", "auto", "en"), strict=True):
            self.responses = [reply({"text": " hello"})]
            self.assertEqual(self.run_provider(openai.OpenAIProvider(model, language), language), "hello")
            sock = self.sockets[-1]
            self.assertEqual(sock.host, "api.openai.com")
            fields = {"model": model}
            if language != "auto":
                fields["languages[]" if model == "gpt-transcribe" else "language"] = language
            if model == "gpt-4o-transcribe-diarize":
                fields["chunking_strategy"] = "auto"
            self.assert_multipart(sock, fields, self.path.read_bytes())
        self.assertEqual(self.requests(), ["POST /v1/audio/transcriptions"] * 5)

    def test_openai_refusal_identifies_model_without_secrets_or_fallback(self):
        self.responses = [reply({"error": KEY}, 403)]
        with self.assertRaisesRegex(RuntimeError, "^whisper-1: OpenAI submission HTTP 403$"):
            self.run_provider(openai.OpenAIProvider("whisper-1", "en"))
        self.assertEqual(len(self.sockets), 1)

    def test_every_provider_uploads_the_compressed_copy_once(self):
        small = self.root / "small.flac"
        small.write_bytes(b"fLaC")
        self.flac.side_effect = lambda path, cleanup: small
        self.responses = [reply({}, 429), reply({"text": "ok"})]
        self.assertEqual(self.run_provider(openai.OpenAIProvider("gpt-transcribe", "en")), "ok")
        self.flac.assert_called_once()
        self.assert_multipart(self.sockets[-1], {"model": "gpt-transcribe", "languages[]": "en"}, b"fLaC", "flac")
        for provider, upload in ((soniox, {"id": "f"}), (assemblyai, {"upload_url": URL})):
            self.responses = [reply(upload), reply({}, 403)] + [reply(b"", 204)] * (provider is soniox)
            with self.assertRaisesRegex(RuntimeError, "HTTP 403"):
                self.run_provider(provider)
        self.assert_multipart(self.sockets[2], {}, b"fLaC", "flac")
        self.assertEqual(self.sockets[5].parse()[2], b"fLaC")

    def test_openai_limit_applies_to_the_compressed_copy(self):
        small = self.root / "small.flac"
        small.write_bytes(b"fLaC")
        with self.path.open("r+b") as stream:
            stream.truncate(openai.LIMIT + 1)
        with self.assertRaisesRegex(RuntimeError, r"^recording too long for OpenAI \(25 MB limit\), and it could not be compressed$"):
            self.run_provider(openai.OpenAIProvider("gpt-transcribe", "en"))
        self.flac.side_effect = lambda path, cleanup: small
        self.responses = [reply({"text": "ok"})]
        self.assertEqual(self.run_provider(openai.OpenAIProvider("gpt-transcribe", "en")), "ok")

    def test_duration_limits_before_upload(self):
        for provider, seconds in ((assemblyai, 0.159), (assemblyai, 36001), (soniox, 18001)):
            with patch.object(remote, "duration", return_value=seconds), self.assertRaises(RuntimeError):
                self.run_provider(provider)
        with self.path.open("r+b") as stream:
            stream.truncate(2_200_000_001)
        with self.assertRaisesRegex(RuntimeError, "2.2 GB"):
            self.run_provider(assemblyai)

    def test_bounded_malformed_and_missing_text_replies(self):
        provider = openai.OpenAIProvider("gpt-transcribe", "en")
        self.responses = [reply(b"x" * 129), reply([]), reply({"text": 42})]
        with patch.object(remote, "MAX_REPLY", 128):
            for reason in ("oversized response", "malformed response", "missing transcript text"):
                with self.assertRaisesRegex(RuntimeError, reason):
                    self.run_provider(provider)


class PollDelayTests(unittest.TestCase):
    def test_no_minute_exceeds_the_limit_of_assemblyai(self):
        times, now = [], 0.0
        while now < 600:
            times.append(now)
            now += remote.poll_delay(now, assemblyai.POLL_LONGEST)
        busiest = max(sum(start <= t < start + 60 for t in times) for start in times)
        self.assertLess(busiest, 60)
        self.assertLess(times[1], 0.3)


class KeptSocket:
    """A TLS socket that answers several requests, until it has no replies left."""

    def __init__(self, replies):
        self.replies = list(replies)
        self.sent = b""
        self.idle = ssl.SSLWantReadError()
        self.closed = False
        self.timeout = None

    def settimeout(self, value):
        self.timeout = value

    def recv(self, size):
        if isinstance(self.idle, Exception):
            raise self.idle
        return self.idle

    def sendall(self, data):
        self.sent += bytes(data)

    def makefile(self, mode):
        return io.BytesIO(self.replies.pop(0) if self.replies else b"")

    def close(self):
        self.closed = True

    def requests(self):
        return re.findall(rb"(?:GET|POST|DELETE) (\S+) HTTP", self.sent)


class LinkTests(unittest.TestCase):
    DICTATION = [reply({"id": "f"}), reply({"id": "j"}), reply({"status": "processing"}),
                 reply({"status": "completed"}), reply({"text": "hello"}), reply(b"", 204), reply(b"", 204)]

    def setUp(self):
        self.path = Path(self.enterContext(tempfile.TemporaryDirectory())) / "archive.wav"
        with wave.open(str(self.path), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(b"\0\1" * 16000)
        self.now = 1000.0
        self.enterContext(patch.object(remote.time, "monotonic", side_effect=lambda: self.now))
        self.enterContext(patch.object(remote.time, "sleep"))
        self.enterContext(patch.object(retries, "retry_paused", return_value=False))
        self.enterContext(patch.object(compress, "flac", side_effect=lambda path, cleanup: path))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.offers = []
        self.enterContext(patch.object(http.client.HTTPSConnection, "connect", autospec=True,
                                       side_effect=self.connect))

    def connect(self, connection):
        offer = self.offers.pop(0)
        if isinstance(offer, Exception):
            raise offer
        connection.sock = offer

    def dictate(self, before_stop=lambda link: None):
        with contextlib.ExitStack() as cleanup:
            link = cleanup.enter_context(soniox.connect())
            link._settle()
            before_stop(link)
            return soniox.transcribe_recording(self.path, 17, KEY, cleanup, "en")

    def test_one_early_connection_carries_the_whole_dictation(self):
        sock = KeptSocket(self.DICTATION)
        self.offers = [sock]
        self.assertEqual(self.dictate(lambda link: self.assertEqual(sock.sent, b"")), "hello")
        self.assertEqual(sock.requests(), [
            b"/v1/files", b"/v1/transcriptions", b"/v1/transcriptions/j", b"/v1/transcriptions/j",
            b"/v1/transcriptions/j/transcript", b"/v1/transcriptions/j", b"/v1/files/f"])
        self.assertEqual(sock.timeout, 4)  # Deletions keep their own short timeout.
        self.assertTrue(sock.closed)
        self.assertEqual(remote.Link.active, {})

    def test_a_connection_the_server_dropped_is_replaced_before_sending(self):
        for idle in (b"", b"H", ConnectionResetError()):
            with self.subTest(idle=idle):
                dropped, fresh = KeptSocket([]), KeptSocket(self.DICTATION)
                dropped.idle = idle
                self.offers = [dropped, fresh]
                self.assertEqual(self.dictate(), "hello")
                self.assertEqual((dropped.sent, dropped.closed), (b"", True))
                self.assertEqual(len(fresh.requests()), 7)

    def test_a_long_recording_keeps_the_connection_fresh(self):
        old, new = KeptSocket([]), KeptSocket(self.DICTATION)
        self.offers = [old, new]

        def speak(link):
            link.refresh()
            self.assertEqual(self.offers, [new], "replaced too early")
            self.now += remote.REFRESH_AFTER
            link.refresh()
            link._settle()

        self.assertEqual(self.dictate(speak), "hello")
        self.assertEqual((old.sent, old.closed), (b"", True))

    def test_an_old_connection_is_not_trusted(self):
        old, new = KeptSocket([]), KeptSocket(self.DICTATION)
        self.offers = [old, new]

        def stall(link):
            self.now += remote.TRUST_FOR

        self.assertEqual(self.dictate(stall), "hello")
        self.assertEqual((old.sent, old.closed), (b"", True))

    def test_waiting_after_the_handshake_counts_as_age(self):
        old, new = KeptSocket([]), KeptSocket(self.DICTATION)
        self.offers = [old, new]
        with contextlib.ExitStack() as cleanup:
            link = cleanup.enter_context(soniox.connect())
            link.opening[0].join()
            self.now += remote.TRUST_FOR  # For example, retries were paused at stop.
            self.assertEqual(soniox.transcribe_recording(self.path, 17, KEY, cleanup, "en"), "hello")
        self.assertEqual((old.sent, old.closed), (b"", True))

    def test_a_failed_replacement_does_not_renew_the_old_connection(self):
        old, new = KeptSocket([]), KeptSocket(self.DICTATION)
        self.offers = [old, ConnectionRefusedError(), new]

        def speak(link):
            self.now += remote.REFRESH_AFTER
            link.refresh()
            link.opening[0].join()
            link.refresh()
            self.assertIsNone(link.opening, "retried at once")
            self.now += remote.REFRESH_AFTER - 1

        self.assertEqual(self.dictate(speak), "hello")
        self.assertEqual((old.sent, old.closed), (b"", True))

    def test_a_failed_early_connection_does_not_fail_the_dictation(self):
        self.offers = [ConnectionRefusedError(), KeptSocket(self.DICTATION)]
        self.assertEqual(self.dictate(), "hello")

    def test_a_kept_connection_never_replays_a_submission(self):
        sock = KeptSocket([reply({"id": "f"})])  # Dies after the submission is sent.
        self.offers = [sock]
        with self.assertRaisesRegex(RuntimeError, "^Soniox submission outcome unknown$"):
            self.dictate()
        self.assertEqual(sock.requests(), [b"/v1/files", b"/v1/transcriptions"])
        self.assertTrue(sock.closed)

    def test_a_refusal_ends_the_connection(self):
        refused, fresh = KeptSocket([reply({"id": "f"}), reply({}, 403)]), KeptSocket([reply(b"", 204)])
        self.offers = [refused, fresh]
        with self.assertRaisesRegex(RuntimeError, "Soniox submission HTTP 403"):
            self.dictate()
        self.assertEqual(fresh.requests(), [b"/v1/files/f"])
        self.assertTrue(refused.closed)

    def test_leaving_does_not_wait_for_a_stuck_connection(self):
        stuck, release = threading.Event(), threading.Event()
        self.addCleanup(release.set)
        with patch.object(http.client.HTTPSConnection, "connect", side_effect=lambda: stuck.set() or release.wait()):
            with soniox.connect() as link:
                thread = link.opening[0]
                self.assertTrue(stuck.wait(10))
            self.assertTrue(thread.is_alive())
