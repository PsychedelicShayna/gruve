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
