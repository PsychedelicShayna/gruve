"""Recording gates on known signals only. No microphone or cloud provider."""
import io
from pathlib import Path
import unittest
from unittest.mock import patch
import wave

import numpy as np

from . import vad
from .test_vad import Scores
from ..core.gates import CaptureOptions


def tone(freq, level=8000):
    return np.round(level * np.sin(2 * np.pi * freq * np.arange(vad.FRAME) / vad.RATE)).astype("<i2")


class GateTest(unittest.TestCase):
    def test_level_and_band_screen_before_inference(self):
        model = Scores([.21, .45])
        gate = vad.FrameGate(CaptureOptions(threshold=30, floor_db=-45, band_percent=65), session=model)
        self.assertFalse(gate.accepts(tone(500, level=30)))
        self.assertFalse(gate.accepts(tone(31)))
        self.assertFalse(gate.accepts(tone(6500)))
        self.assertEqual(model.frames, [])
        self.assertFalse(gate.accepts(tone(1000)))
        self.assertTrue(gate.accepts(tone(1000)))
        self.assertEqual(len(model.frames), 2)

    def test_long_quiet_resets_detector_context_and_bypasses_the_model(self):
        model = Scores([1, 1])
        gate = vad.FrameGate(CaptureOptions(floor_db=-45), session=model)
        self.assertTrue(gate.accepts(tone(500)))
        for _ in range(32):
            self.assertFalse(gate.accepts(tone(0)))
        self.assertTrue(gate.accepts(tone(500)))
        self.assertEqual(len(model.frames), 2)
        np.testing.assert_array_equal(model.frames[-1]["state"], 0)
        np.testing.assert_array_equal(model.frames[-1]["input"][0, :vad.CONTEXT], 0)

    def test_no_model_for_level_only_and_partial_final_words_keep_padding(self):
        options = CaptureOptions("off", floor_db=-50)
        with patch.object(vad, "load_session") as load:
            samples = bytes(96 * vad.FRAME * 2) + tone(300)[:24].tobytes()
            output = io.BytesIO()
            self.assertIsNone(vad.record_speech(io.BytesIO(samples), output, options))
            self.assertEqual(output.getvalue(), samples[-(vad.RATE * 4 + 48):])
            load.assert_not_called()

    def test_missing_earshot_keeps_audio_and_warns(self):
        samples = tone(300).tobytes()
        output = io.BytesIO()
        with patch.object(vad, "CUTTER", Path("/nonexistent/gruve-segments")), patch("sys.stderr", io.StringIO()):
            warning = vad.record_speech(io.BytesIO(samples), output, CaptureOptions("earshot"))
        self.assertEqual(output.getvalue(), samples)
        self.assertIn("without trimming", warning)

    @unittest.skipUnless(vad.CUTTER.is_file(), "build gruve-segments for the Earshot detector")
    def test_earshot_resets_on_a_gap_without_restarting_the_worker(self):
        gate = vad.FrameGate(CaptureOptions("earshot", floor_db=-48))
        self.addCleanup(gate.close)
        gate.accepts(tone(500))
        worker = gate.earshot
        for _ in range(100):
            self.assertFalse(gate.accepts(tone(0)))
        self.assertTrue(gate.reset)
        gate.accepts(tone(500))
        self.assertIs(gate.earshot, worker)
        self.assertFalse(gate.reset)

    @unittest.skipUnless(vad.CUTTER.is_file(), "build gruve-segments for the Earshot detector")
    def test_earshot_silence_speech_and_release(self):
        options = CaptureOptions("earshot")
        with patch.object(vad, "load_session") as load:
            output = io.BytesIO()
            self.assertIsNone(vad.record_speech(io.BytesIO(bytes(48000)), output, options))
            self.assertEqual(output.getvalue(), b"")
            gate = vad.FrameGate(options)
            self.addCleanup(gate.close)
            with wave.open(str(Path(__file__).parent / "listener/fixtures/known/jfk.wav")) as source:
                self.assertTrue(any(gate.accepts(np.frombuffer(pcm, dtype="<i2"))
                                    for pcm in iter(lambda: source.readframes(vad.FRAME), b"")))
            worker = gate.earshot
            gate.close()
            self.assertEqual(worker.returncode, 0)
            load.assert_not_called()
