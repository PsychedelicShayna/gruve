import json
import tempfile
import unittest
from pathlib import Path

from .engines import AFTER_STOP, STREAMING
from .gates import CaptureOptions
from .segmentation import Segmentation


class GateSettingsTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))

    def test_preserves_existing_segmentation_and_resets_independently(self):
        old = Segmentation.path("xai", self.root)
        old.parent.mkdir()
        old.write_text('{"soft":7,"hard":13,"speech_only":false}')
        old_settings = Segmentation.read("xai", self.root)
        self.assertFalse(old_settings.options.enabled)
        self.assertIsNone(old_settings.pause_db)
        custom = CaptureOptions("earshot", floor_db=-40, band_percent=60, max_seconds=600)
        segmented = Segmentation(5, 9, True, custom, -47)
        segmented.store("xai", self.root)
        self.assertEqual(Segmentation.read("xai", self.root), segmented)
        self.assertEqual(Segmentation.read("assemblyai", self.root), Segmentation())
        self.assertEqual(CaptureOptions.read("xai", AFTER_STOP, self.root), CaptureOptions())
        self.assertFalse(CaptureOptions.read("xai", STREAMING, self.root).enabled)
        custom.store("xai", AFTER_STOP, self.root)
        Segmentation().store("xai", self.root)
        self.assertEqual(CaptureOptions.read("xai", AFTER_STOP, self.root), custom)
        self.assertEqual(Segmentation.read("xai", self.root).soft, 6)
        self.assertEqual(old.stat().st_mode & 0o777, 0o600)

    def test_streaming_keeps_timing_but_has_its_own_cap_and_timeout(self):
        with self.assertRaisesRegex(ValueError, "uninterrupted"):
            CaptureOptions().store("soniox", STREAMING, self.root)
        timed = CaptureOptions("off", max_seconds=20, timeout=30)
        timed.store("soniox", STREAMING, self.root)
        self.assertEqual(CaptureOptions.read("soniox", STREAMING, self.root), timed)
        self.assertEqual(CaptureOptions.read("soniox", AFTER_STOP, self.root), CaptureOptions())

    def test_refuses_bogus_values_before_capture(self):
        for bad in (dict(floor_db=-1), dict(floor_db=False), dict(detector="other"),
                    dict(threshold=0), dict(band_percent=101), dict(max_seconds=-1),
                    dict(timeout=601), dict(timeout=True), dict(detector=[])):
            with self.assertRaises(ValueError):
                CaptureOptions(**bad)
        with self.assertRaises(ValueError):
            CaptureOptions.read("../where", AFTER_STOP, self.root)
        with self.assertRaises(ValueError):
            Segmentation(capture=CaptureOptions("off"))
        with self.assertRaises(ValueError):
            Segmentation(pause_db=-9)
        with self.assertRaises(ValueError):
            CaptureOptions.read("xai", "unsupported", self.root)
        path = Segmentation.path("xai", self.root)
        path.parent.mkdir()
        path.write_text(json.dumps({"capture": {"detector": "nope"}}))
        with self.assertRaisesRegex(ValueError, "Reset invalid"):
            Segmentation.read("xai", self.root)
