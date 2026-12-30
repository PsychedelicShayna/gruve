import unittest

from .preview import Preview


def segment(number, state, words=""):
    return {"type": "segment", "id": number, "state": state, "text": words,
            "from": (number - 1) * 8000, "to": number * 8000}


class PreviewTests(unittest.TestCase):
    def test_drafts_reordered_finals_and_corrections(self):
        lines = []
        preview = Preview(lines.append)
        for entry in [segment(1, "listening"), segment(1, "listening", "one"),
                      segment(1, "pending", "one"), segment(1, "pending", "won"),
                      segment(2, "text", "again"), segment(1, "text", "on"),
                      segment(1, "corrected", "won"), {"type": "done"}]:
            preview.update(entry)
        self.assertEqual(preview.transcript(), "won again")
        self.assertEqual([line["seq"] for line in lines], list(range(1, len(lines) + 1)))
        self.assertEqual([line["audio"] for line in lines], sorted(line["audio"] for line in lines))
        first = [line["event"] for line in lines if line["event"].get("seg") == 1]
        self.assertEqual(sum(e["type"] == "speech.end" for e in first), 1)
        self.assertEqual([(e["rev"], e["last"]) for e in first if "rev" in e],
                         [(1, False), (2, False), (3, False), (4, True), (5, True)])
        self.assertFalse(lines[-1]["event"]["active"])

    def test_a_voice_take_can_name_its_spoken_ending(self):
        lines = []
        Preview(lines.append).instruct("over")
        self.assertEqual(lines[-1]["event"], dict(type="notice", text="voice take", hint="over", problem=None))
        self.assertEqual(lines[-1]["seq"], 2)

    def test_no_submission_after_a_failure_or_unexpected_eof(self):
        lines = []
        preview = Preview(lines.append)
        preview.update(segment(1, "text", "first"))
        with self.assertRaises(ValueError):
            preview.transcript()
        preview.update(segment(2, "pending", "provisional"))
        preview.update({"type": "done"})
        self.assertEqual(lines[-2]["event"]["type"], "text.failed")
        with self.assertRaises(ValueError):
            preview.transcript()

    def test_reject_invalid_fields_before_updating_the_draft(self):
        preview = Preview(lambda line: None)
        for field, value in (("id", True), ("id", -1), ("from", 9000), ("to", 2**64), ("text", None)):
            with self.assertRaises(ValueError):
                preview.update(segment(1, "text") | {field: value})
        self.assertFalse(preview.segments)

    def test_temporary_backpressure_and_fade_do_not_block_submission(self):
        from threading import Event
        from unittest.mock import Mock, patch
        from .preview import window

        unblock, delivered, fade = Event(), Event(), Event()
        received = bytearray()

        def write(data):
            unblock.wait(2)
            received.extend(data[:32])
            if b'"active": false' in received:
                delivered.set()
            return min(len(data), 32)

        child = Mock()
        child.stdin.__enter__ = Mock()
        child.stdin.__exit__ = Mock()
        child.stdin.write.side_effect = write
        child.wait.side_effect = lambda: fade.wait(2)
        try:
            with patch("subprocess.Popen", return_value=child), window() as preview:
                for _ in range(300):
                    preview.update(segment(1, "listening"))
                preview.update(segment(1, "text", "ready"))
                preview.update({"type": "done"})
                unblock.set()
                self.assertTrue(delivered.wait(1))
            self.assertIn(b'"text": "ready"', received)
            self.assertFalse(child.kill.called)
        finally:
            fade.set()
