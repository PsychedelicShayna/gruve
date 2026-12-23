import contextlib
import io
import json
import unittest

from .phrases import phrase, split_key


class PhrasesTest(unittest.TestCase):
    def test_only_speech_with_text_is_handled(self):
        for line, text in (
                (json.dumps({"label": "speech", "text": " Hello. "}), "Hello."), (json.dumps({"text": "Hello."}), "Hello."),
                (json.dumps({"label": "music", "text": "Hello."}), None), (json.dumps({"label": "speech", "text": " "}), None),
                (json.dumps({"label": "speech"}), None)):
            with self.subTest(line):
                self.assertEqual(phrase(line), text)
        with contextlib.redirect_stderr(io.StringIO()) as log:
            self.assertIsNone(phrase('{"text": "cut o'))
        self.assertIn("not JSON", log.getvalue())

    def test_a_key_at_the_end(self):
        for text, split in (
                ("Ship it. Press enter.", ("Ship it.", "Return")), ("Send.", ("", "Return")),
                ("Well, hit Enter!", ("Well,", "Return")), ("one two backspace", ("one two", "BackSpace")),
                ("Next field, tab", ("Next field,", "Tab")), ("Open the center", ("Open the center", None)),
                ("Enter the room.", ("Enter the room.", None)), ("", ("", None))):
            with self.subTest(text):
                self.assertEqual(split_key(text), split)


if __name__ == "__main__":
    unittest.main()
