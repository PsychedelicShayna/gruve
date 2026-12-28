"""Dictating through a file, from the window: begin, look at the last dictation, and end."""
import unittest

from .testing import WindowCase  # This skips all tests where there is no Qt.

from gruve.apps.editor.drive import wait
from gruve.nodes.editor import menus
from gruve.nodes.editor.tree import Row
from gruve.nodes.testing import DictationCase

NOTES = '''\
from gruve.nodes import *


def tidy(text):
    return text.strip().upper()


@graph
def process(heard):
    tidied = tidy(heard)
    return paste(tidied)
'''


class Dictating(WindowCase, DictationCase):
    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)
        self.start("notes.py")
        self.dictating = self.window.dictating

    def list_rows(self, path="notes.py"):
        menu = menus.make_tree_menu(self.window, Row("file", path))
        return [action.text() for action in menu.actions() if action.isEnabled()]

    def find_mark(self, path="notes.py"):
        return self.window.mark_files().get(path, "")

    def test_a_button_begins_and_ends_it(self):
        self.type("Go# more<Esc>")
        self.push("Use for dictation")
        self.assertTrue((self.home / "notes.py").read_text().endswith("# more\n"))  # GRUVE reads what is saved.
        self.assertIn("GRUVE dictates through notes.py now", self.window.drawing.said)
        self.assertEqual(self.find_mark(), "in use")
        self.assertEqual(self.dictate(" hello "), (["HELLO"], None))
        self.assertNotIn("Use for dictation", self.list_rows())
        self.find_widget("Used for dictation").click()
        self.choose(self.find_menu(), "Stop using for dictation")
        self.assertEqual((self.find_mark(), self.list_presets()), ("", {}))
        self.assertIn("Your words are pasted as you say them", self.window.drawing.said)
        self.find_widget("Use for dictation")

    def test_what_cannot_run_is_not_used(self):
        self.type("gg/upper<CR>cwupper(<Esc>")
        self.push("Use for dictation")
        self.assertIn("notes.py cannot be used yet. Line 5", self.window.drawing.said)
        self.type("uggOfrom words import tidy<Esc>")
        self.push("Use for dictation")
        self.assertIn("notes.py cannot be used yet. Line 1: there is no words.py", self.window.drawing.said)
        self.assertEqual(self.list_presets(), {})

    def test_a_name_that_gruve_has_already_is_asked_for(self):
        (self.presets / "notes.post.py").write_text("mine")
        self.choose(menus.make_tree_menu(self.window, Row("file", "notes.py")), "Use for dictation")
        self.assertIn("which was not made here", self.read_label("Details"))
        self.answer("my-notes")
        self.assertEqual(self.find_mark(), "in use")
        self.assertEqual((self.presets / "notes.post.py").read_text(), "mine")
        self.assertIn("my-notes.post.py", self.list_presets())

    def test_the_last_dictation_can_be_tried_again(self):
        self.push("Use for dictation")
        self.assertFalse(self.window.bench.last.isVisible())
        self.window.bench.words.setPlainText("typed")
        self.dictate("said")
        wait(self.window.bench.last.isVisible, what="the last dictation")
        self.push("Last dictation")
        self.assertEqual(self.window.bench.words.toPlainText(), "said")
        self.assertEqual(self.window.bench.rows, [("heard", "said"), ("tidied", "SAID"), ("pasted", "SAID")])
        self.assertIn("Your last dictation", self.read_label("Result note"))
        self.assertEqual(self.canvas.results["tidied"].text, "SAID")
        self.assertFalse(self.canvas.is_stale)
        self.type("gg/upper<CR>cwtitle<Esc>")
        self.assertTrue(self.canvas.is_stale)
        self.push("Run")
        wait(lambda: self.window.trying.done, what="the run")
        self.settle()
        self.assertEqual(dict(self.window.bench.rows)["would paste"], "Said")
        self.window.trying.keep_words()
        self.assertEqual(self.window.memory.words["notes.py"], "typed")  # What was said is not ours to keep.

    def test_another_choice_in_gruve_is_seen_here(self):
        self.push("Use for dictation")
        self.assertEqual(self.dictating.dictation.ask_gruve("none"), "")
        wait(lambda: self.find_mark() == "in GRUVE", what="the other choice")
        self.settle()
        self.assertIn("Take out of GRUVE's list", self.list_rows())
        self.push("Use for dictation")
        self.assertEqual(self.find_mark(), "in use")

    def test_a_file_in_use_can_be_renamed_and_deleted(self):
        self.push("Use for dictation")
        self.window.filing.rename(Row("file", "notes.py"))
        self.answer("ideas")
        self.assertEqual(self.find_mark("ideas.py"), "in use")
        self.assertEqual(self.dictate("hello"), (["HELLO"], None))
        self.window.filing.delete(Row("file", "ideas.py"))
        self.assertIn("GRUVE dictates through ideas.py, and that ends too.", self.read_label("Details"))
        self.push("Delete")
        self.assertEqual(self.list_presets(), {})
        self.assertFalse((self.home / "ideas.py").exists())


if __name__ == "__main__":
    unittest.main()
