"""Offline provider event fixtures. No recorder or network required."""
import asyncio
import base64
import contextlib
import json
import struct
import unittest
from unittest.mock import Mock, patch
from urllib.parse import parse_qs, urlsplit

from . import streaming
from .stream_protocol import ADAPTERS, AssemblyAI, Grok, OpenAI, ProtocolError, Soniox, resample
from ...core.engines import RECOGNITION, STREAMING, models
from ...service.engine_specs import engine_spec


class WireFormats(unittest.TestCase):
    def test_each_cloud_stream_names_an_explicit_model_and_one_adapter(self):
        for name, item in RECOGNITION.items():
            if item.mode != STREAMING or item.provider == "local":
                continue
            argv = engine_spec(name, {})["argv"]
            self.assertEqual(argv[3:-2], ["gruve.transcribe.cloud.streaming", "--provider", item.provider,
                                         "--model", item.model])
            route = ADAPTERS[item.provider](item.model, "en")
            self.assertTrue(route.url.startswith("wss://"))
            if route.initial:
                data = json.loads(route.initial)
                reported = data["model"] if item.provider == "soniox" else (
                    data["session"]["audio"]["input"]["transcription"]["model"])
            else:
                query = parse_qs(urlsplit(route.url).query)
                reported, = query["speech_model" if item.provider == "assemblyai" else "model"]
            self.assertEqual(reported, item.model)
        self.assertIn("gpt-live-transcribe", models("openai", STREAMING))
        with self.assertRaises(ValueError):
            streaming.Streaming("openai", "gpt-4o-transcribe-diarize")
        with self.assertRaises(ValueError):
            streaming.Streaming("soniox", "stt-async-v6")

    def test_soniox_replaces_provisional_suffix_and_never_commits_a_draft(self):
        stream = Soniox("stt-rt-v6", "auto")
        self.assertNotIn("language_hints", json.loads(stream.initial))
        self.assertFalse(stream.update({"tokens": [{"text": "the", "is_final": True},
                                                     {"text": " tie", "is_final": False}]}))
        self.assertEqual(stream.text, "the tie")
        with self.assertRaises(ProtocolError):
            stream.update({"tokens": [], "finished": True})
        stream.update({"tokens": [{"text": " time", "is_final": True},
                                   {"text": "<end>", "is_final": True},
                                   {"text": "<fin>", "is_final": True}]})
        self.assertTrue(stream.update({"finished": True}))
        self.assertEqual(stream.text, "the time")
        self.assertEqual(stream.end[-1], "")

    def test_assemblyai_formats_a_previous_turn_and_holds_unfinished_ones(self):
        stream = AssemblyAI("assemblyai-stt-3-7-realtime", "en")
        for n, text in [(0, "we"), (1, "Later."), (0, "We went.")]:
            self.assertFalse(stream.update(dict(type="Turn", turn_order=n, transcript=text, end_of_turn=True)))
        self.assertEqual(stream.text, "We went. Later.")
        self.assertTrue(stream.update({"type": "Termination"}))
        stream.update(dict(type="Turn", turn_order=2, transcript="Never", end_of_turn=False))
        with self.assertRaises(ProtocolError):
            stream.update({"type": "Termination"})

    def test_grok_can_finalize_twice_and_finish_with_an_empty_confirmation(self):
        stream = Grok("grok-voice-transcribe-2.0", "en")
        for start, text, final in ((0, "tie", False), (0, "time", True), (0, "Time", True),
                                   (1, "", False), (1.1, "Time", True)):
            stream.update(dict(type="transcript.partial", start=start, text=text, is_final=final))
        self.assertEqual(stream.text, "Time Time")
        self.assertTrue(stream.update({"type": "transcript.done", "text": ""}))
        self.assertEqual(stream.text, "Time Time")
        stream.update(dict(type="transcript.partial", start=2, text="again", is_final=False))
        with self.assertRaises(ProtocolError):
            stream.update({"type": "transcript.done", "text": ""})

    def test_grok_utterance_can_supersede_multiple_confirmed_chunks(self):
        stream = Grok("grok-voice-transcribe-2.0", "en")
        for start, duration, text, end in (
                (0, 2.5, "Go.", True), (3.0, 3.533, "A", False), (6.533, 4.267, "B", False),
                (10.8, 2.4, "C", False), (3.0, 10.5, "A B C.", True), (13.5, 2, "Go.", True)):
            stream.update(dict(type="transcript.partial", start=start, duration=duration,
                               text=text, is_final=True, speech_final=end))
        self.assertTrue(stream.update({"type": "transcript.done", "text": ""}))
        self.assertEqual(stream.text, "Go. A B C. Go.")

    def test_openai_matches_the_committed_item_and_replaces_deltas(self):
        stream = OpenAI("gpt-live-transcribe", "es")
        settings = json.loads(stream.initial)["session"]["audio"]["input"]
        self.assertIsNone(settings["turn_detection"])
        self.assertEqual(settings["transcription"]["languages"], ["es"])
        stream.update(dict(type=stream.prefix+"delta", item_id="one", delta="buen"))
        with self.assertRaises(ProtocolError):
            stream.update(dict(type=stream.prefix+"completed", item_id="one", transcript="wrong"))
        stream.update(dict(type="input_audio_buffer.committed", item_id="one"))
        with self.assertRaises(ProtocolError):
            stream.update(dict(type=stream.prefix+"completed", item_id="two", transcript="wrong"))
        self.assertTrue(stream.update(dict(type=stream.prefix+"completed", item_id="one", transcript="Buenos días.")))
        self.assertEqual(stream.text, "Buenos días.")

    def test_resampling_preserves_pcm_sign_and_duration(self):
        pcm = struct.pack("<hhhh", -3000, 0, 3000, 6000)
        self.assertEqual(struct.unpack("<hhhhhh", resample(pcm)), (-3000, -1000, 1000, 3000, 5000, 6000))
        payload = json.loads(OpenAI("gpt-transcribe", "en").audio(bytes(3200)))
        self.assertEqual(payload["type"], "input_audio_buffer.append")
        self.assertEqual(len(base64.b64decode(payload["audio"])), 4800)


class FakeSocket:
    def __init__(self):
        self.sent = []
        self.inbox = asyncio.Queue()

    async def send(self, data):
        self.sent.append(data)
        if data == "":
            self.inbox.put_nowait({"tokens": [{"text": "hello", "is_final": True}], "finished": True})

    async def recv(self):
        message = await self.inbox.get()
        if isinstance(message, Exception):
            raise message
        return json.dumps(message)


class Exchange(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.stream = Soniox("stt-rt-v6", "en")
        self.ws = FakeSocket()
        self.events = []

    async def run_session(self, audio):
        session = Mock()
        session.audio = audio
        return await asyncio.wait_for(streaming.exchange(
            self.ws, self.stream, session, self.events.append, model="stt-rt-v6"), 2)

    async def test_mic_finishes_before_provider_and_preserves_partial_packet(self):
        async def audio(block):
            yield b"a" * (block - 1)
            yield b"bcd"
        text = await self.run_session(audio)
        self.assertEqual(text, "hello")
        self.assertEqual(self.ws.sent[1], b"a"*3199 + b"b")
        self.assertEqual(self.ws.sent[2], b"cd" + bytes(3198))
        self.assertEqual(self.ws.sent[3], bytes(6400))
        self.assertEqual(self.events[-2]["to"], 1601)
        self.assertEqual(self.events[-2]["state"], "text")
        self.assertEqual(self.events[-1], {"type": "done"})

    async def test_remote_close_or_early_finish_cannot_deliver_provisional_text(self):
        async def audio(block):
            yield bytes(block)
            await asyncio.Event().wait()
        for end in (EOFError(), {"finished": True}, {"error_code": 401, "error": "private"}):
            self.ws = FakeSocket()
            self.ws.inbox.put_nowait({"tokens": [{"text": "hello", "is_final": True}]})
            self.ws.inbox.put_nowait(end)
            with self.assertRaises((ProtocolError, EOFError)) as result:
                await self.run_session(audio)
            self.assertNotIn("private", str(result.exception))
            self.assertFalse(any(e.get("state") == "text" for e in self.events))

    async def test_stream_error_is_sanitized_and_does_not_submit_a_file(self):
        @contextlib.asynccontextmanager
        async def fail(url, authorization):
            raise ValueError("connection failed " + authorization)
            yield
        provider = streaming.Streaming("soniox", "stt-rt-v6")
        provider.key = "private"
        with patch.object(streaming, "connection", fail):
            with self.assertRaisesRegex(RuntimeError, "^stt-rt-v6 stream failed before confirmation$"):
                await provider.recognize(Mock(), self.events.append)

    async def test_rejects_truncated_audio_even_if_a_final_frame_is_ready(self):
        async def audio(block):
            yield b"a"
        with self.assertRaisesRegex(ProtocolError, "Incomplete PCM"):
            await self.run_session(audio)
        self.assertNotIn("", self.ws.sent)
