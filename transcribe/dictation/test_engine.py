"""An explicit stop must include the last PCM write, with no second recorder."""
import asyncio
import contextlib
import os
from pathlib import Path
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import wave

from . import engine
from .__main__ import CUTTER
from ..follow import Follower
from ...core.segmentation import Segmentation


class GrowingFile(unittest.TestCase):
    def setUp(self):
        root = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(patch.dict(os.environ, XDG_CONFIG_HOME=root, XDG_STATE_HOME=root))
        self.raw = Path(root) / "capture.pcm"
        self.raw.touch()

    def test_drain_the_final_write_even_after_the_archive_unlinks_pcm(self):
        first = threading.Event()
        data = bytearray()

        async def work(session, emit):
            async for part in session.audio():
                data.extend(part)
                first.set()
            return "all words"

        session = Follower(self.raw, work, overlay=False)
        with self.raw.open("ab", buffering=0) as recorder:
            recorder.write(b'a' * 32)
            self.assertTrue(first.wait(2))
            recorder.write(b'b' * 90001)
        self.raw.unlink()
        self.assertEqual(session.finish(2), "all words")
        self.assertEqual(data, b'a' * 32 + b'b' * 90001)
        session.thread.join(2)
        self.assertFalse(session.thread.is_alive())
        self.assertTrue(session.source.closed)

    def test_cancel_discards_and_terminates_a_reader_even_during_startup(self):
        async def blocked(session, emit):
            await asyncio.Event().wait()

        for timeout in (True, False):
            session = Follower(self.raw, blocked, overlay=False)
            if timeout:
                with self.assertRaises(TimeoutError):
                    session.finish(0.025)
            else:
                session.cancel()
            session.thread.join(2)
            self.assertFalse(session.thread.is_alive())
            self.assertTrue(session.source.closed)
            self.assertIsNone(session.text)

    def test_early_result_does_not_wait_for_cleanup(self):
        async def work(session, emit):
            await session.stop.wait()
            session.ready("all done")
            await asyncio.Event().wait()

        session = Follower(self.raw, work, overlay=False)
        self.assertEqual(session.finish(2), "all done")
        session.cancel()
        session.thread.join(2)
        self.assertFalse(session.thread.is_alive())

    def test_saved_timing_is_per_provider_validated_and_overridable(self):
        custom = Segmentation(8, 13, False)
        custom.store("soniox")
        self.assertEqual(Segmentation.read("soniox"), custom)
        self.assertEqual(Segmentation.read("xai"), Segmentation())
        with patch.object(engine.job, "preflight"):
            provider = engine.Segments("soniox", soft=5)
            provider.preflight()
            self.assertEqual(provider.settings, Segmentation(5, 13, False))
            self.assertFalse(provider.SPEECH_ONLY)
            Segmentation().store("soniox")
            provider.preflight()
            self.assertEqual(provider.settings, Segmentation(5, 10))
        for args in ((0, 5), (4, 4), (8, 7), (8, 31), (True, 10), (6, 10, 1)):
            with self.assertRaises(ValueError):
                Segmentation(*args)
        with self.assertRaises(ValueError):
            Segmentation.read("../escape")

    @unittest.skipUnless(CUTTER.is_file(), "build the GRUVE cutter for PCM tests")
    def test_service_runs_the_cutter_against_the_archive_and_joins_in_order(self):
        with wave.open(str(CUTTER.parents[3] / "listener/fixtures/known/jfk.wav")) as audio:
            self.raw.write_bytes(audio.readframes(audio.getnframes()))
        seen = []

        class Workers:
            def __init__(self, options):
                self.options = options

            async def __aenter__(self):
                return self

            async def __aexit__(self, *_):
                pass

            async def recognize(self, options, path, accept):
                seen.append((options.provider, options.model))
                if path.stem == "1":
                    await asyncio.sleep(0.04)
                accept(path.stem)

        with patch.object(engine.job, "preflight"), patch.object(engine.dictation, "Workers", Workers):
            selected = engine.Segments("assemblyai", "en", 5, 5, "universal-2")
            selected.preflight()
            selected.begin_capture(self.raw)
            text = selected.transcribe_recording(self.raw, 5, "fixture", SimpleNamespace(), "en")
        self.assertGreaterEqual(len(seen), 2)
        self.assertEqual(set(seen), {("assemblyai", "universal-2")})
        self.assertEqual(text, " ".join(str(i) for i in range(1, 1 + len(seen))))

    def test_partial_failure_retries_whole_recording_on_exact_original_model(self):
        selected = engine.Segments("soniox", model="stt-async-v5")
        worker = Mock(spec=["transcribe_recording"])
        worker.transcribe_recording.return_value = "whole"
        selected.session = Mock(warnings=[], **{"finish.side_effect": RuntimeError("missing segment")})
        with patch.object(engine.job, "recognizer", return_value=worker) as load:
            with contextlib.ExitStack() as cleanup:
                self.assertEqual(selected.transcribe_recording(self.raw, 20, "key", cleanup, "en"), "whole")
                self.assertIn("whole recording", cleanup.model_warning)
            load.assert_called_once_with("soniox", "stt-async-v5", "en")
            worker.transcribe_recording.assert_called_once_with(self.raw, 20, "key", cleanup, "en")
        self.assertIsNone(selected.session)
