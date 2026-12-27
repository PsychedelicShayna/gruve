import contextlib
import io
import os
import unittest
from unittest.mock import Mock

from .job import choose_model, recognizer, serve
from ...core.engines import models


class Selection(unittest.TestCase):
    def test_standalone_preserves_old_default_and_accepts_file_models(self):
        self.assertEqual(choose_model("openai", None, "en"), "gpt-4o-mini-transcribe")
        for provider in ("soniox", "assemblyai", "openai"):
            for model in models(provider):
                self.assertEqual(recognizer(provider, model, "en").model, model)

    def test_refuse_streams_wrong_models_and_ambiguous_language_before_capture(self):
        for args in (("openai", "universal-2", "en"), ("soniox", "stt-rt-v6", "en"),
                     ("local", "nemotron-streaming-en-0.6b", "en"), ("assemblyai", None, "auto")):
            with self.assertRaises(ValueError):
                choose_model(*args)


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
