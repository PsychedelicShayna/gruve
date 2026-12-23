from itertools import permutations
import unittest

from .compose import Draft


def record(pieces, order=None, enabled=False):
    events = []
    draft = Draft(events.append, resolve_corrections=enabled)
    for i in range(len(pieces)):
        draft.heard({"type": "segment", "state": "pending", "id": i + 1,
                     "from": i * 16000, "to": (i + 1) * 16000, "text": ""})
    for i in order if order is not None else range(len(pieces)):
        draft.answer(i + 1, pieces[i])
    draft.finish()
    return draft.transcript(), events


class SpokenCorrections(unittest.TestCase):
    def test_raw_and_corrected_are_separate(self):
        for pieces in [
            ["Book for Tuesday, no, Wednesday."],
            ["Book for Tuesday.", "No, Wednesday."],
            ["Book for Tuesday, no,", "Wednesday."],
            ["Book for Tuesday,", "no,", "Wednesday."],
        ]:
            for order in permutations(range(len(pieces))):
                self.assertEqual(record(pieces, order)[0], " ".join(pieces))
                result, events = record(pieces, order, enabled=True)
                self.assertEqual(result, "Book for Wednesday.")
                self.assertEqual(events[-1], {"type": "done"})
                self.assertEqual(sum(e["type"] == "done" for e in events), 1)
                parts = {e["id"]: e["text"] for e in events if e.get("state") in ("text", "corrected")}
                self.assertEqual(" ".join(parts[k] for k in sorted(parts) if parts[k]), result)

    def test_ambiguous_phrases_and_unanswered_segments(self):
        for sentence in ["Tuesday? No, Wednesday.", "Tuesday. No. Wednesday.",
                         "Tuesday, no meetings Wednesday.", "Tuesday no Wednesday shifts.",
                         "We work Tuesday. No Wednesday.", "Tuesday or Wednesday.", "Tuesday, no, Tuesday.", "Ten, no, twelve.",
                         "John, no, Jon.", "I mean Wednesday.", "Tuesday, no, April."]:
            self.assertEqual(record([sentence], enabled=True)[0], sentence)
        self.assertEqual(record(["Tuesday,", "", "no, Wednesday."], enabled=True)[0],
                         "Tuesday, no, Wednesday.")

    def test_explicit_edit_cues_and_multiple_revisions(self):
        for earlier, later, expected in [
            ("For August, I", "mean September.", "For September."),
            ("Tuesday", "no Wednesday", "Wednesday"),
            ("Pick Monday,", "make that Friday.", "Pick Friday."),
            ("Tuesday, no, Wednesday,", "no, Thursday.", "Thursday."),
        ]:
            self.assertEqual(record([earlier, later], enabled=True)[0], expected)

    def test_a_following_sentence_does_not_undo_the_replacement(self):
        pieces = ["Book for Tuesday,", "no Wednesday.", "Bring lunch."]
        for order in permutations(range(3)):
            self.assertEqual(record(pieces, order, enabled=True)[0], "Book for Wednesday. Bring lunch.")

    def test_a_fully_repeated_cue_is_not_a_gap(self):
        pieces = ["Book for Tuesday,", "no, make that", "no, make that Wednesday."]
        for order in permutations(range(3)):
            text = Draft(lambda e: None, resolve_corrections=True)
            for i, start in enumerate([0, 80000, 121600]):
                text.heard({"type": "segment", "state": "pending", "id": i + 1,
                            "from": start, "to": start + 80000, "text": ""})
            for i in order:
                text.answer(i + 1, pieces[i])
            self.assertEqual(text.transcript(), "Book for Wednesday.")
