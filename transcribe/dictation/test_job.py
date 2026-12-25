import contextlib
import io
import os
import unittest
from unittest.mock import Mock

from .job import serve


class Connection(unittest.TestCase):
    def test_two_requests_share_a_connection_and_answer_before_cleanup(self):
        read, write = os.pipe()
        output = io.StringIO()
        seen = []

        def transcribe(path, timeout, key, cleanup, language):
            cleanup.callback(lambda: seen.append(output.getvalue()))
            return path.stem

        provider = Mock()
        provider.connect.return_value = contextlib.nullcontext(Mock())
        provider.transcribe_recording.side_effect = transcribe
        with os.fdopen(write, "w") as files:
            files.write('"1.wav"\n"2.wav"\n')
        with os.fdopen(read) as files:
            serve(provider, "en", files, output)
        provider.connect.assert_called_once()
        self.assertEqual(seen, ['"1"\n', '"1"\nready\n"2"\n'])
        self.assertEqual(output.getvalue(), '"1"\nready\n"2"\nready\n')
