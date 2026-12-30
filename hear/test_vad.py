"""Exercise the growing-file scanner without a microphone or model download."""
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
import wave

import numpy as np

from . import vad


class Scores:
    def __init__(self, scores):
        self.scores = iter(scores)
        self.frames = []

    def run(self, outputs, inputs):
        self.frames.append({name: value.copy() for name, value in inputs.items()})
        return np.array([[next(self.scores)]], dtype=np.float32), inputs["state"] + 1


class RecordingGateTests(unittest.TestCase):
    def test_voice_clock_keeps_only_measured_silence_and_preserves_real_preroll(self):
        frame = b'zz' * vad.FRAME
        result = io.BytesIO()
        with patch.object(vad, 'load_session', return_value=Scores([1] + [0] * 200 + [1])):
            vad.record_speech(io.BytesIO(frame * 202), result, keep_clock=True)
        pad = vad.RATE * 4
        expected = frame + (frame * 200)[:pad] + bytes(len(frame) * 200 - 2 * pad) + (frame * 200)[-pad:] + frame
        self.assertEqual(result.getvalue(), expected)

    def gate(self, scores, audio):
        result = io.BytesIO()
        with patch.object(vad, 'load_session', return_value=Scores(scores)):
            vad.record_speech(io.BytesIO(audio), result)
        return result.getvalue()

    def test_silence_stays_local_and_the_last_partial_word_survives(self):
        frame = bytes(vad.FRAME * 2)
        self.assertEqual(self.gate([0] * 100, frame * 100), b'')
        self.assertEqual(self.gate([0] * 100 + [1], frame * 100 + b'ab'),
                         bytes(2 * 2 * vad.RATE) + b'ab')

    def test_padding_does_not_duplicate_a_short_pause(self):
        audio = np.arange(200 * vad.FRAME, dtype='<i2').tobytes()
        result = self.gate([1] + [0] * 98 + [1] + [0] * 100, audio)
        self.assertEqual(result, audio[:100 * vad.FRAME * 2 + vad.RATE * 4])

    def test_model_failure_flushes_pending_and_future_samples(self):
        audio = np.arange(12 * vad.FRAME, dtype='<i2').tobytes()
        with patch('sys.stderr', io.StringIO()):
            self.assertEqual(self.gate([0] * 4, audio), audio)
            output = io.BytesIO()
            with patch.object(vad, 'load_session', side_effect=RuntimeError):
                vad.record_speech(io.BytesIO(audio), output)
            self.assertEqual(output.getvalue(), audio)


class SpeechScanTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.audio = root / "archive.wav"
        self.raw = root / "inprogress/capture.pcm"
        self.raw.parent.mkdir(mode=0o700)
        self.raw.touch()

    def scan(self, session):
        scan = vad.SpeechScan(self.raw, session)
        self.addCleanup(scan.close)
        return scan

    def archive(self):
        pcm = self.raw.read_bytes()
        with wave.open(str(self.audio), "wb") as output:
            output.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            output.writeframes(pcm[:len(pcm) // 2 * 2])
        self.raw.unlink()
        return self.audio.read_bytes()

    def test_split_growing_reads_limit_and_unlinked_tail(self):
        session = Scores([1, 1, 1, 1])
        scan = self.scan(session)
        pcm = np.arange(-512, 517, dtype="<i2").tobytes() + b"\xff"
        with self.raw.open("ab", buffering=0) as writer:
            writer.write(pcm[:101])
            scan.advance()
            scan.advance()
            self.assertEqual(session.frames, [])
            writer.write(pcm[101:])
            scan.advance(limit=1)
            self.assertEqual(len(session.frames), 1)
        original = self.archive()
        self.assertEqual(scan.finish(self.audio), self.audio)
        self.assertTrue(scan.reader.closed)
        self.assertEqual(self.audio.read_bytes(), original)
        first, second, last = session.frames
        self.assertEqual(first["sr"].shape, ())
        self.assertEqual(first["sr"].dtype, np.int64)
        self.assertEqual(first["sr"].item(), 16000)
        self.assertEqual(first["state"].shape, (2, 1, 128))
        self.assertEqual(first["state"].dtype, np.float32)
        self.assertEqual(first["input"].shape, (1, 576))
        self.assertEqual(first["input"].dtype, np.float32)
        np.testing.assert_array_equal(first["state"], 0)
        np.testing.assert_array_equal(second["state"], 1)
        np.testing.assert_array_equal(last["state"], 2)
        np.testing.assert_array_equal(first["input"][0, :64], 0)
        np.testing.assert_array_equal(first["input"][0, 64:], np.arange(-512, 0) / 32768)
        np.testing.assert_array_equal(second["input"][0, :64], first["input"][0, -64:])
        np.testing.assert_array_equal(last["input"][0, :69], np.arange(448, 517) / 32768)
        np.testing.assert_array_equal(last["input"][0, 69:], 0)
        self.raw.write_bytes(pcm[:1024])
        self.scan(session).advance()
        np.testing.assert_array_equal(session.frames[-1]["state"], 0)
        np.testing.assert_array_equal(session.frames[-1]["input"][0, :64], 0)

    def test_internal_and_edge_gaps_keep_only_speech_side_padding(self):
        gap = b"\x02\x00" * (40 * 512)
        first = b"\x01\x00" * 512
        second = b"\x03\x00" * (70 * 512)
        self.raw.write_bytes(gap + first + gap + second + gap)
        session = Scores([0] * 40 + [0.15] + [0] * 40 + [1] * 70 + [0] * 40)
        scan = self.scan(session)
        scan.advance()
        self.assertEqual(len(session.frames), 32)
        original = self.archive()
        trimmed = scan.finish(self.audio)
        self.assertEqual(trimmed.parent, self.raw.parent)
        self.assertEqual(trimmed.stat().st_mode & 0o777, 0o600)
        self.assertTrue(scan.reader.closed)
        with wave.open(str(trimmed), "rb") as result:
            self.assertEqual(result.readframes(result.getnframes()), gap[:8000] + first + gap[:16000] + second + gap[:8000])
        scan.close()
        self.assertFalse(trimmed.exists())
        self.assertEqual(self.audio.read_bytes(), original)

    def test_partial_frame_counts_only_real_samples_at_gap_threshold(self):
        for length in (19199, 19200):
            with self.subTest(length=length):
                self.raw.write_bytes(b"\x01\x00" * 512 + b"\x00\x00" * length)
                scan = self.scan(Scores([1] + [0] * 38))
                self.archive()
                prepared = scan.finish(self.audio)
                if length < 19200:
                    self.assertEqual(prepared, self.audio)
                else:
                    with wave.open(str(prepared), "rb") as result:
                        self.assertEqual(result.getnframes(), 512 + 4000)

    def test_what_a_pause_predicts_is_what_stopping_in_it_keeps(self):
        pcm = np.arange(120 * 512, dtype="<i2").tobytes()
        # Two loud frames are too short for speech, so the second pause goes on.
        scores = [0] * 5 + [1] * 10 + [0] * 45 + [1] * 10 + [0] * 10 + [1] * 2 + [0] * 5 + [1] * 8 + [0] * 25
        self.assertEqual(len(scores), 120)
        predictions = 0
        for frames in range(1, 121):
            with self.subTest(frames=frames):
                self.raw.write_bytes(pcm[:frames * 1024])
                scan = self.scan(Scores(scores))
                scan.at_pauses = True
                for _ in range(frames):
                    scan.advance(limit=1)
                spans = scan.if_stopped_now()
                self.archive()
                prepared = scan.finish(self.audio)
                if spans is None:
                    continue
                predictions += 1
                with wave.open(str(prepared), "rb") as result:
                    kept = result.readframes(result.getnframes())
                self.assertEqual(kept, b"".join(pcm[start * 2:end * 2] for start, end in spans))
                self.assertGreater(end := spans[-1][1], 0)
                self.assertLessEqual(end, frames * 512)
                scan.close()
        # All of each pause except its first quarter second.
        # The first two frames of speech could still be such a sound, but not
        # after the second pause has already ignored two.
        self.assertEqual(predictions, (45 - 7 + 2) + (17 - 7) + (25 - 7))

    def test_speech_noticed_only_in_places_is_kept(self):
        patchy = [1, 1, 0] * 10
        for before in ([], [0] * 50, [1] * 5 + [0] * 50):
            with self.subTest(before=len(before)):
                pcm = np.arange((len(before) + 30) * 512, dtype="<i2").tobytes()
                kept = []
                for at_pauses in (False, True):
                    self.raw.write_bytes(pcm)
                    scan = self.scan(Scores(before + patchy))
                    scan.at_pauses = at_pauses
                    self.archive()
                    with wave.open(str(scan.finish(self.audio)), "rb") as result:
                        kept.append(result.readframes(result.getnframes()))
                    scan.close()
                self.assertEqual(*kept)
                self.assertTrue(kept[1].endswith(pcm[-30 * 1024:]))

    def test_silence_between_ignored_sounds_is_still_cut(self):
        scores = [1] * 5 + [0] * 60 + [1] + [0] * 60 + [1] + [0] * 60 + [1] * 5
        self.raw.write_bytes(bytes(len(scores) * 1024))
        cuts = []
        for at_pauses in (False, True):
            scan = self.scan(Scores(scores))
            scan.at_pauses = at_pauses
            scan.advance(limit=len(scores))
            cuts.append(scan.cuts)
            scan.close()
        self.assertEqual(len(cuts[0]), 3)
        self.assertEqual(*cuts)

    def test_pauses_are_places_in_the_trimmed_audio_and_never_move(self):
        self.raw.write_bytes(bytes(150 * 1024))
        # Leading silence, then gaps too short to count, kept, and shortened.
        scores = [0] * 40 + [1] * 10 + [0] * 15 + [1] * 10 + [0] * 16 + [1] * 10 + [0] * 38 + [1] * 5 + [0] * 6
        self.assertEqual(len(scores), 150)
        lead, padding = 40 * 512 - vad.PADDING, vad.PADDING
        kept = 75 * 512 - lead + padding
        cut = 101 * 512 - lead + padding
        seen = [[]]
        scan = self.scan(Scores(scores))
        for _ in scores:
            scan.advance(limit=1)
            if scan.pauses() != seen[-1]:
                seen.append(scan.pauses())
        self.assertEqual(seen, [[], [kept], [kept, cut]])
        self.archive()
        prepared = scan.finish(self.audio)
        self.assertEqual(scan.pauses(), [kept, cut])
        with wave.open(str(prepared), "rb") as result:
            self.assertEqual(result.getnframes(), cut + padding + 11 * 512)

    def test_silence_even_short_or_partial_skips_upload(self):
        for length in (1, 512, 20000):
            with self.subTest(length=length):
                self.raw.write_bytes(b"\x00\x00" * length)
                scan = self.scan(Scores([0.149] * 40))
                original = self.archive()
                self.assertIsNone(scan.finish(self.audio))
                self.assertTrue(scan.reader.closed)
                self.assertEqual(self.audio.read_bytes(), original)

    def test_invalid_score_is_deferred_until_after_archive(self):
        for invalid in (float("nan"), float("inf"), float("-inf")):
            with self.subTest(invalid=invalid):
                session = Scores([invalid, 1])
                self.raw.write_bytes(bytes(2048))
                scan = self.scan(session)
                scan.advance()
                scan.advance()
                self.assertEqual(len(session.frames), 1)
                original = self.archive()
                with self.assertRaisesRegex(RuntimeError, "VAD scan failed"):
                    scan.finish(self.audio)
                self.assertTrue(scan.reader.closed)
                self.assertEqual(self.audio.read_bytes(), original)

    def test_copy_failure_and_discard_close_all_scratch(self):
        self.raw.write_bytes(bytes(41 * 1024))
        scan = self.scan(Scores([1] + [0] * 40))
        original = self.archive()
        with patch.object(scan, "_copy", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                scan.finish(self.audio)
        self.assertEqual(list(self.raw.parent.iterdir()), [])
        self.assertEqual(self.audio.read_bytes(), original)
        self.raw.touch()
        discarded = self.scan(Scores([]))
        discarded.close()
        self.assertTrue(discarded.reader.closed)

    def test_preflight_verifies_model_before_caching_warmed_cpu_session(self):
        root = self.audio.parent
        model = root / "gruve/silero-v6.2.onnx"
        model.parent.mkdir()
        ort = Mock()
        vad.load_session.cache_clear()
        self.addCleanup(vad.load_session.cache_clear)
        with patch.dict(os.environ, {"XDG_DATA_HOME": str(root)}), patch.dict(sys.modules, onnxruntime=ort):
            with self.assertRaisesRegex(RuntimeError, "install the verified"):
                vad.load_session()
            model.write_bytes(b"invalid")
            with self.assertRaisesRegex(RuntimeError, "install the verified"):
                vad.load_session()
            ort.InferenceSession.assert_not_called()
            with patch.object(vad, "MODEL_SHA256", vad.hashlib.sha256(b"invalid").hexdigest()):
                ort.InferenceSession.return_value = Scores([float("nan")])
                with self.assertRaisesRegex(RuntimeError, "Cannot load Silero"):
                    vad.load_session()
                session = Scores([0])
                ort.InferenceSession.return_value = session
                self.assertIs(vad.load_session(), session)
                self.assertIs(vad.load_session(), session)
                self.assertEqual(ort.InferenceSession.call_count, 2)
                self.assertEqual(len(session.frames), 1)
                options = ort.SessionOptions.return_value
                self.assertEqual(options.intra_op_num_threads, 1)
                self.assertEqual(options.inter_op_num_threads, 1)
                self.assertEqual(ort.InferenceSession.call_args.kwargs["providers"], ["CPUExecutionProvider"])
