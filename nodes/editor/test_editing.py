"""The source and the canvas show the same text, and follow each other."""
import os
import unittest

from .testing import WindowCase, click, drag, press  # This skips all tests where there is no Qt.

from PySide6.QtWidgets import QLineEdit

from gruve.apps.editor.drive import wait
from gruve.nodes.editor.tree import Row

NOTES = '''\
from gruve.nodes import *
from shared.text import tidy


def shout(text, times=1):
    return text.upper() + "!" * times


@graph
def polish(text):
    loud = shout(text, times=2)
    return loud


@graph
def process(heard):
    made = polish(tidy(heard))
    return paste(made)
'''


class Begin(WindowCase):
    def test_an_empty_folder_offers_one_thing_to_do(self):
        self.start()
        self.assertEqual(self.read_label("Welcome"), "Begin with a post-processor")
        self.push("New post-processor")
        self.answer()
        self.assertEqual((self.home / "notes.py").read_text(encoding="utf-8"),
                         "from gruve.nodes import *\n\n\n@graph\ndef process(heard):\n    return paste(heard)\n")
        self.assertEqual([*self.canvas.graph.nodes], ["heard", "paste", "return"])
        self.assertEqual(self.window.buffers.find_changed(), [])

    def test_a_name_that_python_has_already_is_refused_while_it_is_typed(self):
        self.start()
        self.push("New post-processor")
        self.find_widget("Name", QLineEdit).setText("json")
        self.assertIn("Python already has a module `json`", self.read_label("Problem with the name"))
        self.assertFalse(self.find_widget("Create").isEnabled())

    def test_a_folder_opens_with_the_post_processor_that_was_changed_last(self):
        for when, path in enumerate(("old.py", "newer.py", "newest.py", "shared/text.py")):
            text = "def tidy(text):\n    return text\n" if "/" in path else NOTES
            os.utime(self.write(path, text), (when, when))
        self.start()
        self.assertEqual((self.wiring.file, self.window.source.buffer.path), ("newest.py", "newest.py"))
        for path, after in (("newest.py", "newer.py"), ("newer.py", "old.py"), ("old.py", None)):
            self.window.filing.delete(Row("file", path))
            self.settle()
            self.assertEqual(self.wiring.file, after)
        self.assertEqual(self.read_label("Welcome"), "Begin with a post-processor")
        self.write("mail.py", NOTES)  # Another program can bring one, too.
        wait(lambda: self.wiring.file == "mail.py", what="the graph of a new file")

    def test_a_file_without_a_graph_opens_next_to_the_one_that_uses_it(self):
        self.write("notes.py", NOTES)
        self.write("shared/text.py", "def tidy(text):\n    return text.strip()\n")
        self.start("shared/text.py")
        self.assertEqual((self.window.source.buffer.path, self.wiring.file), ("shared/text.py", "notes.py"))

    def test_a_file_that_is_not_there_is_missed_aloud(self):
        self.write("notes.py", NOTES)
        self.start("mail.py")
        self.assertEqual(self.wiring.file, "notes.py")
        self.assertIn("mail.py is not in ", self.read_label("Status"))

    def test_a_post_processor_with_a_syntax_error_says_so_until_it_is_mended(self):
        self.write("notes.py", NOTES.replace("process(heard)", "process(heard"))
        self.write("shared/text.py", "def tidy(text):\n    return text.strip()\n")
        self.start()
        self.assertEqual((self.wiring.file, self.wiring.problem.line), ("notes.py", 16))
        self.assertEqual(self.read_label("Welcome"), "This cannot be drawn yet")
        self.type("gg/process<CR>A<BS>):<Esc>")
        self.assertEqual((self.wiring.problem, [*self.canvas.graph.nodes]),
                         (None, ["heard", "tidy", "made", "paste", "return"]))


class Both(WindowCase):
    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)
        self.write("shared/text.py", "def tidy(text):\n    return text.strip()\n")
        self.start("notes.py")

    def find_line(self):
        return self.window.source.call.text()

    def test_a_selected_node_shows_its_function_wherever_that_is(self):
        self.canvas.choose(["tidy"])
        self.settle()
        self.assertEqual(self.window.source.buffer.path, "shared/text.py")
        self.assertEqual(self.find_line(), "made = polish(tidy(heard))")
        self.canvas.choose(["paste"])
        self.settle()
        self.assertEqual(self.window.source.title.text(), "The library, gruve.nodes")
        self.assertTrue(self.window.source.editor.read_only)
        self.assertEqual(self.find_line(), "return paste(made)")

    def test_a_click_on_a_node_shows_its_code_although_it_was_selected_already(self):
        click(self.canvas, self.find_middle("tidy"))
        self.settle()
        self.window.show_source("notes.py", 1)
        self.settle()
        self.assertEqual(self.canvas.selection, ["tidy"])
        click(self.canvas, self.find_middle("tidy"))
        self.settle()
        self.assertEqual(self.window.source.buffer.path, "shared/text.py")

    def test_a_file_from_the_list_selects_the_nodes_that_use_what_it_shows(self):
        self.canvas.choose(["made"])
        self.window.choose_row(Row("file", "shared/text.py"))
        self.assertEqual((self.canvas.selection, self.find_line()), (["tidy"], "made = polish(tidy(heard))"))
        self.window.choose_row(Row("file", "notes.py"))
        self.assertEqual((self.canvas.selection, self.find_line()), ([], ""))

    def test_the_cursor_in_the_source_selects_the_node(self):
        self.type("gg/made = <CR>")
        self.assertEqual(self.canvas.selection, ["made"])
        self.type("gg/def shout<CR>")
        self.assertEqual((self.wiring.name, self.canvas.selection), ("process", []))

    def test_the_cursor_in_another_graph_enters_it_and_comes_back(self):
        self.type("gg/loud = <CR>")
        self.assertEqual([stop.graph for stop in self.wiring.trail], ["process", "polish"])
        self.assertEqual(self.canvas.selection, ["loud"])
        self.type("/made = <CR>")
        self.assertEqual([stop.graph for stop in self.wiring.trail], ["process"])

    def test_a_text_that_cannot_be_drawn_keeps_the_last_graph(self):
        nodes = [*self.canvas.graph.nodes]
        self.type("gg/return paste<CR>O    if made:<Esc>")
        self.assertEqual(self.wiring.problem.line, self.line_of("return paste"))
        self.assertTrue(self.canvas.is_old)
        self.assertEqual([*self.canvas.graph.nodes], nodes)
        self.window.wiring.delete(["made"])  # Not while nobody knows what the text means.
        self.settle()
        self.assertIn("Line ", self.window.drawing.said)
        self.type("u")
        self.assertIsNone(self.wiring.problem)
        self.assertFalse(self.canvas.is_old)

    def test_a_wire_that_is_gone_is_missed_where_it_is_used(self):
        self.type("gg/made = <CR>dd")
        problem = self.wiring.problem
        self.assertEqual((problem.line, problem.why), (17, "nothing here is called `made`."))
        self.assertFalse(self.canvas.is_old)  # Everything else can be drawn, and mended here.
        self.assertTrue(self.canvas.looks["paste"].ports[0].is_needed)
        drag(self.canvas, self.find_out("heard"), self.find_middle("paste"))
        self.settle()
        self.assertEqual((self.read_body(), self.wiring.problem), (["return paste(heard)"], None))

    def test_the_line_above_the_source_rewrites_the_node(self):
        self.canvas.choose(["made"])
        self.settle()
        call = self.window.source.call
        call.setText("made = polish(heard")
        call.editingFinished.emit()
        self.settle()
        self.assertEqual((call.property("look"), self.read_body()[0]), ("bad", "made = polish(tidy(heard))"))
        press(call, "<Esc>")
        self.assertEqual(self.find_line(), "made = polish(tidy(heard))")
        call.setText("made = polish(heard)")
        call.editingFinished.emit()
        self.settle()
        self.assertEqual(self.read_body()[0], "made = polish(heard)")

    def test_a_graph_opens_with_a_double_click_and_is_left_by_its_name(self):
        self.window.open_node("made")
        self.settle()
        self.assertEqual((self.wiring.name, self.wiring.prefix), ("polish", "made/"))
        self.push("Graph process")
        self.assertEqual(self.wiring.name, "process")

    def test_typing_and_the_canvas_share_one_undo(self):
        before = self.read()
        self.type("gg/upper<CR>ciwlower<Esc>")
        self.canvas.choose(["made"])
        self.window.wiring.edit(lambda sketch: sketch.rename("made", None, "done"))
        self.settle()
        self.window.undo()
        self.settle()
        self.assertEqual(self.read(), before.replace("upper", "lower"))
        self.window.undo()
        self.settle()
        self.assertEqual(self.read(), before)


if __name__ == "__main__":
    unittest.main()
