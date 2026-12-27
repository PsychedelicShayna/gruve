import tempfile
import unittest
import wave
from pathlib import Path

from .envelope import checked, preview


class PreviewTest(unittest.TestCase):
    def test_quiet_and_loud_samples(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "take.wav"
            self.assertIsNone(preview(path))
            with wave.open(str(path), "wb") as f:
                f.setparams((1, 2, 16000, 0, "NONE", ""))
                f.writeframes(b"\0\0" * 32000 + b"\0\x80" * 32000)
            self.assertEqual(preview(path), {"ms": 4000, "peaks": [0] * 60 + [100] * 60})
            path.write_bytes(b"damaged")
            self.assertIsNone(preview(path))

    def test_extras_do_not_reach_history(self):
        self.assertEqual(checked(dict(ms=10, peaks=[0], path="discard")), dict(ms=10, peaks=[0]))
        for peaks in ([], [True], [-1], [101], [1] * 121, "10", None):
            self.assertIsNone(checked(dict(ms=20000, peaks=peaks)))
