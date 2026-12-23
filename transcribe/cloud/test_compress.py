"""Compression must be lossless, private to the recording, and optional."""
import array
import math
import os
from pathlib import Path
import random
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import wave

from . import compress
from .. import batch


class CompressTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.workdir = self.root / "inprogress"
        self.workdir.mkdir()
        self.path = self.root / "archive.wav"
        noise = random.Random(7)
        pcm = array.array("h", (int(9000 * math.sin(n / 9)) + noise.randint(-40, 40) for n in range(16000)))
        with wave.open(str(self.path), "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", "not compressed"))
            wav.writeframes(pcm.tobytes())

    def only(self, *programs):
        """A PATH that holds just these programs."""
        tools = Path(tempfile.mkdtemp(dir=self.root))
        for program in programs:
            (tools / program).symlink_to(shutil.which(program))
        return patch.dict(os.environ, PATH=str(tools))

    @unittest.skipUnless(shutil.which("ffmpeg"), "ffmpeg decodes the copy")
    def test_either_encoder_keeps_every_sample(self):
        ffmpeg = shutil.which("ffmpeg")
        with wave.open(str(self.path), "rb") as wav:
            pcm = wav.readframes(wav.getnframes())
        for program in filter(shutil.which, ("flac", "ffmpeg")):
            with self.subTest(program=program), batch.RecordingCleanup(self.workdir) as cleanup:
                with self.only(program):
                    copy = compress.flac(self.path, cleanup)
                self.assertTrue(copy.is_relative_to(self.workdir))
                self.assertLess(copy.stat().st_size, self.path.stat().st_size)
                decoded = subprocess.run([ffmpeg, "-loglevel", "error", "-i", str(copy), "-f", "s16le", "-"],
                                         check=True, capture_output=True).stdout
                self.assertEqual(decoded, pcm)
            self.assertFalse(copy.exists())

    def test_without_an_encoder_the_original_is_sent(self):
        with self.only(), batch.RecordingCleanup(self.workdir) as cleanup:
            self.assertEqual(compress.flac(self.path, cleanup), self.path)

    def test_a_failing_encoder_leaves_the_original(self):
        with patch.object(subprocess, "run", side_effect=subprocess.CalledProcessError(1, "flac")), \
                batch.RecordingCleanup(self.workdir) as cleanup:
            self.assertEqual(compress.flac(self.path, cleanup), self.path)
        self.assertEqual(list(self.workdir.iterdir()), [])

    def test_a_stuck_encoder_does_not_hold_up_the_recording(self):
        for program in ("flac", "ffmpeg"):
            stuck = self.root / program
            stuck.write_text("#!/bin/sh\nwhile :; do :; done\n")
            stuck.chmod(0o755)
        with (patch.dict(os.environ, PATH=f"{self.root}:/usr/bin:/bin"), patch.object(compress, "TIMEOUT", .1),
              batch.RecordingCleanup(self.workdir) as cleanup):
            self.assertEqual(compress.flac(self.path, cleanup), self.path)


if __name__ == "__main__":
    unittest.main()
