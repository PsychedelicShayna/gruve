import asyncio
import contextlib
import io
import tempfile
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from . import engine


class SegmentsTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.folder = Path(directory.name)
        self.raw = self.folder / 'capture.pcm'
        self.raw.touch()
        self.heard = bytearray()
        self.enterContext(patch.object(engine, 'state_home', lambda: self.folder / 'state'))
        self.enterContext(patch.object(engine, 'show_words', lambda: self.folder / 'show-words'))
        self.enterContext(patch.object(engine.dictation, 'Workers', self.workers))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.engine = engine.Segments('xai', 'en', 6, 10)
        self.engine.whole = SimpleNamespace(transcribe_recording=lambda *args: 'the whole recording')

    @contextlib.asynccontextmanager
    async def workers(self, options):
        yield SimpleNamespace(recognize=None)

    def record(self, dictate):
        """Write a recording in three parts, then stop as the batch host does."""
        with patch.object(engine.dictation, 'dictate', dictate):
            self.engine.begin_capture(self.raw)
            with self.raw.open('ab') as output:
                for part in (b'a' * 70000, b'b' * 10, b'c' * 3):
                    output.write(part)
                    output.flush()
                    time.sleep(.05)
            self.raw.unlink()  # The host moves the finished recording into the archive first.
            return self.engine.transcribe_recording(None, 5, None, None, 'en')

    async def listen(self, options, folder, stop, emit, request):
        pipe = SimpleNamespace(write=self.heard.extend, drain=lambda: asyncio.sleep(0), close=lambda: None)
        await options.feed(pipe, stop)
        return 'the pieces'

    def test_every_byte_until_stop_is_heard(self):
        self.assertEqual(self.record(self.listen), 'the pieces')
        self.assertEqual(self.heard, b'a' * 70000 + b'b' * 10 + b'c' * 3)
        self.assertEqual(list((self.folder / 'state/gruve/dictation').iterdir()), [])

    def test_a_failed_piece_falls_back_to_the_whole_recording(self):
        async def fail(*args):
            raise RuntimeError('Incomplete dictation, missing segments [2]')
        self.assertEqual(self.record(fail), 'the whole recording')

    def test_pieces_without_words_are_checked_once_more(self):
        async def silent(*args):
            return ''
        self.assertEqual(self.record(silent), 'the whole recording')

    def test_a_recording_goes_on_if_the_pieces_cannot_start(self):
        with patch.object(engine, 'Session', side_effect=OSError('disk full')):
            self.engine.begin_capture(self.raw)
        self.assertEqual(self.engine.transcribe_recording(None, 5, None, None, 'en'), 'the whole recording')

    def test_the_next_recording_starts_clean(self):
        self.assertEqual(self.record(self.listen), 'the pieces')
        self.raw.touch()
        self.heard.clear()
        self.assertEqual(self.record(self.listen), 'the pieces')
        self.assertEqual(len(self.heard), 70013)
