import unittest

from .draft import Document, Edit, Frame, Refused


class DraftTests(unittest.TestCase):
    def setUp(self):
        self.d = Document()

    def change(self, text, instruction="Luna, change red to blue.", **kwargs):
        frame = self.d.update(text)
        proposal = frame.propose(Edit("change", instruction, "red", "blue", **kwargs))
        return self.d.commit(frame, proposal)

    def test_trailing_speech_survives_in_same_or_later_segment(self):
        raw = "A red kite. Luna, change red to blue. And another one."
        changed = self.change(raw)
        self.assertEqual(changed.text, "A blue kite. And another one.")
        later = self.d.update(raw + " Where did it go?")
        self.assertEqual(later.text, "A blue kite. And another one. Where did it go?")
        self.assertEqual(later.text[later.mark.start:later.mark.start + 4], "blue")
        self.assertEqual(later.raw, raw + " Where did it go?")

    def test_revisions_of_recognition_rewind_only_dependent_edits(self):
        raw = "A red kite. Luna, change red to blue."
        self.change(raw)
        self.change(raw + " A red balloon. Luna, change red to blue.")
        self.assertEqual(self.d.frame.text, "A blue kite. A blue balloon.")
        self.assertEqual(self.d.update(raw + " A real balloon.").text, "A blue kite. A real balloon.")
        new = raw.replace("red kite", "read guide")
        self.assertEqual(self.d.update(new).text, new)
        self.assertFalse(self.d.revisions)

    def test_changed_evidence_or_out_of_order_result_cannot_commit(self):
        raw = "A red kite. Luna, change red to blue."
        frame = self.d.update(raw)
        result = frame.propose(Edit("change", "Luna, change red to blue.", "red", "blue"))
        self.d.update(raw + " Actually wait.")
        with self.assertRaises(Refused):
            self.d.commit(frame, result)
        self.assertFalse(self.d.revisions)

    def test_react_to_last_edit_once(self):
        raw = "It was red. Luna, change red to blue."
        self.change(raw)
        frame = self.d.update(raw + " Other words. Leave that one. More words.")
        undo = Edit("undo", "Leave that one.", "", "")
        result = self.d.commit(frame, frame.propose(undo))
        self.assertEqual(result.text, "It was red. Other words. More words.")
        self.assertIsNone(result.mark)
        with self.assertRaises(Refused):
            self.d.update(frame.raw + " Leave that one.").propose(undo)

    def test_insert_multiline_and_keep_instruction(self):
        frame = self.d.update("Cats. Luna add a pair. Next.")
        insert = Edit("insert", "Luna add a pair.", "", "\n\n/\\_/\\\n=   =\n\n", True)
        result = self.d.commit(frame, frame.propose(insert))
        self.assertEqual(result.text, "Cats.\n\n/\\_/\\\n=   =\n\nLuna add a pair. Next.")

    def test_multiline_append_using_a_replacement_keeps_later_speech_off_the_last_line(self):
        for trailing in ("", "\n", "\n\n"):
            with self.subTest(trailing):
                raw = "My list. Luna add two lines."
                doc = Document()
                frame = doc.update(raw)
                replacement = "My list.\nFirst\nSecond" + trailing
                edit = Edit("change", "Luna add two lines.", "My list.", replacement)
                doc.commit(frame, frame.propose(edit))
                combined = raw + " Back to work."
                frame = doc.update(combined)
                self.assertEqual(frame.text, "My list.\nFirst\nSecond" + (trailing or "\n") + "Back to work.")
                frame = doc.update(combined + " Luna undo.")
                undo = Edit("undo", "Luna undo.", "", "")
                self.assertEqual(doc.commit(frame, frame.propose(undo)).text, "My list. Back to work.")

    def test_multiline_replacement_in_a_sentence_preserves_the_existing_tail(self):
        frame = Frame("The first has details. Luna expand it.")
        edit = Edit("change", "Luna expand it.", "first", "first\nsecond\nthird")
        self.assertEqual(frame.propose(edit).output, "The first\nsecond\nthird has details.")

    def test_undo_insert_before_later_speech_restores_word_spacing(self):
        raw = "Cats. Luna add lines."
        frame = self.d.update(raw)
        ins = Edit("insert", "Luna add lines.", "", "First\nSecond")
        self.d.commit(frame, frame.propose(ins))
        frame = self.d.update(raw + " I like them. Luna undo.")
        undo = Edit("undo", "Luna undo.", "", "")
        self.assertEqual(self.d.commit(frame, frame.propose(undo)).text, "Cats. I like them.")

    def test_undo_keeps_a_retained_instruction_separate_from_the_original_words(self):
        for original in ("My list.", "My list"):
            for kind in ("change", "insert"):
                with self.subTest(original=original, kind=kind):
                    doc = Document()
                    command = "Luna add two lines and keep this command."
                    raw = original + " " + command
                    frame = doc.update(raw)
                    anchor = original if kind == "change" else ""
                    edit = Edit(kind, command, anchor, anchor + "\nFirst\nSecond", retain=True)
                    frame = doc.commit(frame, frame.propose(edit))
                    self.assertEqual(frame.text, original + "\nFirst\nSecond\n" + command)
                    frame = doc.update(raw + " Back to work. Undo that.")
                    undo = Edit("undo", "Undo that.", "", "")
                    restored = doc.commit(frame, frame.propose(undo))
                    self.assertEqual(restored.text, raw + " Back to work.")

    def test_undo_inline_newline_before_a_retained_command_preserves_original_spacing(self):
        frame = self.d.update("A term, please. Luna replace term.")
        edit = Edit("change", "Luna replace term.", "term", "item\n", retain=True)
        self.d.commit(frame, frame.propose(edit))
        frame = self.d.update(frame.raw + " Undo that.")
        undo = Edit("undo", "Undo that.", "", "")
        self.assertEqual(self.d.commit(frame, frame.propose(undo)).text, "A term, please. Luna replace term.")

    def test_a_list_rewrite_at_the_end_stays_separate_from_the_next_sentence(self):
        for replacement in ("- a\n- b", "1. a\n2. b", "• a\n• b"):
            with self.subTest(replacement=replacement):
                frame = Frame("a, b. Luna turn this into a list. Next.")
                edit = Edit("change", "Luna turn this into a list.", "a, b.", replacement)
                self.assertEqual(Frame(frame.raw, frame.propose(edit)).text, replacement + "\nNext.")

    def test_a_prose_rewrite_can_end_inside_a_paragraph(self):
        frame = Frame("a, b. Luna rewrite it. Next.")
        edit = Edit("change", "Luna rewrite it.", "a, b.", "First.\n\nSecond.")
        self.assertEqual(Frame(frame.raw, frame.propose(edit)).text, "First.\n\nSecond. Next.")

    def test_remove_and_undo_at_boundaries(self):
        for word, after in (("first", "second third"), ("second", "first third"), ("third", "first second")):
            with self.subTest(word):
                d = Document()
                raw = "first second third Luna delete it."
                f = d.update(raw)
                f = d.commit(f, f.propose(Edit("remove", "Luna delete it.", word, "")))
                self.assertEqual(f.text, after)
                f = d.update(raw + " Luna undo.")
                f = d.commit(f, f.propose(Edit("undo", "Luna undo.", "", "")))
                self.assertEqual(f.text, "first second third")

    def test_preserve_clarification_and_only_edit_prior_text(self):
        raw = "red. Luna fix it. And keep the mark."
        f = self.change(raw, "Luna fix it.", retain=True)
        self.assertEqual(f.text, "blue. Luna fix it. And keep the mark.")
        with self.assertRaises(Refused):
            f.propose(Edit("change", "Luna fix it.", "blue", "red"))

    def test_repeated_missing_partial_or_blank_targets_refused(self):
        f = Frame("red red. Luna change red. Later.")
        for edit in (Edit("change", "Luna change red.", "red", "blue"),
                     Edit("change", "Luna change red.", "Later", "Now"),
                     Edit("change", "una change red.", "red red", "blue"),
                     Edit("remove", "Luna change red.", " ", ""),
                     Edit("change", "Luna change red.", "red red", ""),
                     Edit("repair", "", "ate", "eat")):
            with self.subTest(edit), self.assertRaises(Refused):
                f.propose(edit)
        with self.assertRaises(Refused):
            Frame("aaa. Luna fix it.").propose(Edit("change", "Luna fix it.", "aa", "b"))
        with self.assertRaises(Refused):
            Frame("red. Luna erase.").propose(Edit("remove", "Luna erase.", "red.", ""))

    def test_passive_change_cannot_touch_previous_work_again(self):
        f = self.d.update("I used cloud code. Then I talked.")
        f = self.d.commit(f, f.propose(Edit("repair", "", "cloud code", "Claude Code")))
        self.assertEqual(f.text, "I used Claude Code. Then I talked.")
        with self.assertRaises(Refused):
            f.propose(Edit("repair", "", "Claude Code", "cloud code"))

    def test_non_text_fields_and_controls_refused(self):
        data = dict(kind="keep", instruction="As it is.", find="Tara", replace="")
        self.assertEqual(Edit.parse(data).find, "Tara")
        for bad in (dict(retain=1), dict(find="\0"), dict(replace=2), dict(instruction="\udcff"),
                    dict(kind="send"), dict(code="something"), dict(replace="a"*6001)):
            with self.subTest(bad), self.assertRaises(Refused):
                Edit.parse({**data, **bad})

    def test_never_cut_inside_another_word(self):
        for source in ("hundred", "redacted", "red_hat", "red\u0301"):
            with self.subTest(source), self.assertRaises(Refused):
                self.change(source+" pages. Luna, change red to blue.")
        f = self.d.update("蓝色的花。 Luna change it.")
        rev = f.propose(Edit("change", "Luna change it.", "蓝色", "红色"))
        self.assertEqual(rev.output, "红色的花。")

    def test_passive_spelling_cannot_abbreviate_a_phrase_to_one_letter(self):
        f = self.d.update("Arrival at the train station.")
        with self.assertRaises(Refused):
            f.propose(Edit("repair", "", "the train station", "X"))

    def test_repair_and_undo_leave_neighbouring_punctuation_untouched(self):
        for word in ("cloud code's", "cloud code-based", "(cloud code)", "cloud code  --"):
            with self.subTest(word):
                d = Document()
                raw = f"I used {word} here."
                f = d.update(raw)
                f = d.commit(f, f.propose(Edit("repair", "", "cloud code", "Claude Code")))
                self.assertEqual(f.text, raw.replace("cloud code", "Claude Code"))
                f = d.update(raw + " Luna undo.")
                f = d.commit(f, f.propose(Edit("undo", "Luna undo.", "", "")))
                self.assertEqual(f.text, raw)

    def test_streaming_tail_can_grow_but_target_evidence_cannot(self):
        raw = "A red kite. Luna, change red to blue. The nex"
        self.change(raw)
        self.assertEqual(self.d.update(raw+"t").text, "A blue kite. The next")
        f = self.d.update("I use cloud code")
        self.d.commit(f, f.propose(Edit("repair", "", "cloud code", "Claude Code")))
        self.assertEqual(self.d.update("I use cloud codex").text, "I use cloud codex")
