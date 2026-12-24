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

    def test_questions_and_punctuated_clip_boundaries(self):
        for pieces, expected in [
            (["Can we meet Tuesday, no, Wednesday?"], "Can we meet Wednesday?"),
            (["Book for Tuesday.", "No.", "Wednesday."], "Book for Wednesday."),
            (["Tuesday, I mean.", "Wednesday."], "Wednesday."),
            (["Tuesday, no, Wednesday at three."], "Wednesday at three."),
            (["Tuesday,", "no,", "I", "mean", "Wednesday."], "Wednesday."),
            (["May, no, March."], "March."),
        ]:
            for order in permutations(range(len(pieces))):
                self.assertEqual(record(pieces, order, enabled=True)[0], expected)

    def test_preserve_negation_verbs_and_new_clauses(self):
        for sentence in [
            "The meeting is not on Tuesday. No, Wednesday.",
            "We can't do Monday, no, Friday.",
            "Never on Sunday, no, Monday.",
            "Instead of May, make that April.",
            "Rather than March, I mean June.",
            "We work Tuesday. No, Wednesday is my day off.",
            "Let's do Tuesday, no, Wednesday works better.",
            "When I say Tuesday I mean Wednesday.",
            "On Monday make that Friday report a priority.",
            "We work Tuesday no Wednesday morning shifts.",
            "We may make that March deadline.",
            "You may. No, March is better.",
            "We march, no, April.",
            "In June, no, may.",
            "In June, no, march.",
        ]:
            with self.subTest(sentence=sentence):
                self.assertEqual(record([sentence], enabled=True)[0], sentence)

    def test_late_context_restores_the_entire_phrase(self):
        for pieces in [
            ["The meeting is not", "on Tuesday.", "No, Wednesday."],
            ["We don’t", "work Tuesday,", "no,", "I mean", "Wednesday."],
            ["We work Tuesday.", "No,", "Wednesday", "is my day off."],
            ["On Monday", "make that", "Friday", "report a priority."],
        ]:
            for order in permutations(range(len(pieces))):
                self.assertEqual(record(pieces, order, enabled=True)[0], " ".join(pieces))

    def test_new_local_correction_withdraws_unsupported_judge_edit(self):
        draft = Draft(lambda _: None, resolve_corrections=True)
        for i in range(1, 4):
            draft.heard(dict(id=i, state="pending", to=i * 16000, **{"from": (i-1) * 16000}))
        draft.answer(1, "Meet Sam.")
        draft.answer(2, "Tuesday,")
        draft.revise(1, "Meet Pam.", ["Tuesday,"])
        self.assertEqual(draft.parts[1], "Meet Pam.")
        draft.answer(3, "no, Wednesday.")
        self.assertEqual(draft.transcript(), "Meet Sam. Wednesday.")

    def test_mid_sentence_corrections_and_dates(self):
        for pieces, expected in [
            (["Book for Tuesday, no, Wednesday with Sam."], "Book for Wednesday with Sam."),
            (["Book for Tuesday, no, Wednesday, and bring lunch."], "Book for Wednesday, and bring lunch."),
            (["The deadline is March, no, April 3rd."], "The deadline is April 3rd."),
            (["Book for Tuesday.", "No, Wednesday at three."], "Book for Wednesday at three."),
            (["Tuesday, no,", "Wednesday,", "I mean Thursday."], "Thursday."),
            (["We cannot do Monday, no, Friday."], "We cannot do Monday, no, Friday."),
        ]:
            for order in permutations(range(len(pieces))):
                with self.subTest(pieces=pieces, order=order):
                    self.assertEqual(record(pieces, order, enabled=True)[0], expected)

    def test_context_past_a_pause_or_time_of_day(self):
        for pieces in [
            ["There's no class on Tuesday. No, Wednesday."],
            ["Let's do Tuesday, no, Wednesday morning works better."],
            ["Let's do Tuesday, no, Wednesday morning", "works better."],
            ["We work Tuesday,", "no, Wednesday.", "is my day off."],
            ["The meeting is not.", "on Tuesday.", "No, Wednesday."],
            ["When I say Tuesday, I mean Wednesday."],
        ]:
            for order in permutations(range(len(pieces))):
                with self.subTest(pieces=pieces, order=order):
                    self.assertEqual(record(pieces, order, enabled=True)[0], " ".join(pieces))
        self.assertEqual(record(["Meet Tuesday, no, Wednesday morning at ten."], enabled=True)[0],
                         "Meet Wednesday morning at ten.")

    def test_exclusions_are_not_replacements(self):
        for pieces in [
            ["We have class Monday,", "no Tuesday,", "and no Wednesday."],
            ["No Monday,", "no Tuesday,", "no Wednesday."],
            ["We have shifts Tuesday,", "no Wednesday, and two on Friday."],
            ["No Monday, no Tuesday."],
            ["There's no", "class on Tuesday. No, Wednesday."],
            ["Let's do Tuesday, no, Wednesday at three won’t work."],
            ["We work Tuesday.", "No, Wednesday and Thursday work better."],
            ["We work Tuesday, no, Wednesday", "the office is closed."],
            ["Let's do Tuesday, no, Wednesday at three", "works better."],
            ["We work Tuesday.", "No, Wednesday and Thursday are off."],
        ]:
            for segments in (pieces, [" ".join(pieces)]):
                for order in permutations(range(len(segments))):
                    with self.subTest(segments=segments, order=order):
                        self.assertEqual(record(segments, order, enabled=True)[0], " ".join(pieces))

    def test_follow_up_cue_needs_a_matching_replacement(self):
        for cue in ("no,", "no, make that", "I mean", "make that"):
            for pieces in [["Book for Tuesday, no, Wednesday", cue, "Thursday."],
                           [f"Book for Tuesday, no, Wednesday {cue} Thursday."]]:
                # Without any pause, "I mean" or "make that" could start a clause.
                if len(pieces) == 1 and not cue.startswith("no"):
                    continue
                for order in permutations(range(len(pieces))):
                    with self.subTest(pieces=pieces, order=order):
                        self.assertEqual(record(pieces, order, enabled=True)[0], "Book for Thursday.")
        for tail in ["no, April.", "I mean Wednesday.", "no, Thursday is my day off.", "no,"]:
            pieces = ["Book for Tuesday, no, Wednesday", tail]
            self.assertEqual(record(pieces, enabled=True)[0], " ".join(pieces))

    def test_both_cues_see_late_context_at_the_window_edge(self):
        pieces = ["Meet Tuesday,", "no,", "I", "mean", "Wednesday", "no,", "make",
                  "that", "Thursday", "at", "three", "still", "works better."]
        for order in [range(len(pieces)), reversed(range(len(pieces)))]:
            self.assertEqual(record(pieces, order, enabled=True)[0], " ".join(pieces))

    def test_automatic_period_after_no(self):
        pieces = ["There's no.", "class on Tuesday. No, Wednesday."]
        for order in permutations(range(2)):
            self.assertEqual(record(pieces, order, enabled=True)[0], " ".join(pieces))
