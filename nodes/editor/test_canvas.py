"""Everything that somebody does on the canvas becomes a small edit of the source."""
from pathlib import Path
import unittest
from unittest.mock import patch

from .testing import WindowCase, click, drag, press, send_mouse  # This skips all tests where there is no Qt.

from PySide6.QtCore import QEvent, QPointF, Qt

from gruve.apps.editor import neovim
from gruve.nodes.editor import menus
from gruve.nodes.editor.canvas import Spot

NOTES = '''\
from gruve.nodes import *


def shout(text, times=1):
    return text.upper() + "!" * times


def triage(text):
    return (text, None) if "now" in text else (None, text)


@graph
def polish(text):
    loud = shout(text, times=2)
    return loud


@graph
def process(heard):
    loud = shout(heard)
    return paste(loud)
'''


class WithoutNeovim(WindowCase):
    def test_the_canvas_still_edits_the_source(self):
        with patch.object(neovim, "NEOVIM", Path("/nonexistent/nvim")):
            self.write("notes.py", NOTES)
            self.start("notes.py")
        self.canvas.choose(["loud"])
        self.window.ask_node()
        self.quick_add("tidy")
        self.assertEqual((self.canvas.selection, self.wiring.problem), (["tidy_out"], None))
        self.type("!")
        self.assertIn("    !return text\n", self.read())
        self.window.undo()
        self.window.undo()
        self.settle()
        self.assertEqual(self.read(), NOTES)


class Canvas(WindowCase):
    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)
        self.start("notes.py")

    def test_an_unknown_name_becomes_a_function_that_is_written_next(self):
        self.canvas.choose(["loud"])
        self.window.ask_node()
        self.quick_add("tidy")
        self.assertEqual(self.read_body(), ["loud = shout(heard)", "tidy_out = tidy(loud)", "return paste(loud)"])
        self.assertIn("def tidy(text):\n    return text\n", self.read())
        self.assertEqual(self.canvas.selection, ["tidy_out"])
        line, _ = self.window.source.editor.surface.find_caret_place()
        self.assertEqual(self.read().splitlines()[line], "    return text")
        self.window.undo()
        self.settle()
        self.assertEqual(self.read(), NOTES)

    def test_a_double_click_in_the_library_adds_behind_the_selected_node(self):
        self.canvas.choose(["loud"])
        rows = self.window.library.list
        point = rows.visualItemRect(rows.findItems("copy", Qt.MatchStartsWith)[0]).center()
        click(rows.viewport(), point)
        self.settle()
        self.assertEqual((self.canvas.selection, self.window.source.note.text()), ([], "only to read"))
        send_mouse(rows.viewport(), QEvent.MouseButtonDblClick, point)
        send_mouse(rows.viewport(), QEvent.MouseButtonRelease, point, held=Qt.NoButton)
        self.settle()
        self.assertIn("copy(loud)", self.read_body())
        self.window.open_file("notes.py")
        self.assertEqual(self.window.source.note.text(), "not saved")

    def test_a_wire_is_pulled_from_one_node_to_the_next(self):
        self.window.add_function("notes.py", "triage", Spot((0, 300)))
        self.settle()
        drag(self.canvas, self.find_out("heard"), self.find_in("triage_1", "text"))
        self.settle()
        self.assertIn("triage_1, triage_2 = triage(heard)", self.read_body())
        self.assertIn("# canvas process: triage_1 ", self.read())

    def test_a_wire_that_ends_nowhere_asks_what_to_add_there(self):
        drag(self.canvas, self.find_out("loud"), self.find_out("loud") + QPointF(60, 150))
        self.assertEqual(self.canvas.pull["source"], ("loud", None))  # It stays while somebody chooses.
        self.window.quick_add.close_up()
        self.assertIsNone(self.canvas.pull)
        drag(self.canvas, self.find_out("loud"), self.find_out("loud") + QPointF(60, 150))
        self.quick_add(".strip()")
        self.assertIn("strip_out = loud.strip()", self.read_body())

    def test_two_wires_at_one_input_are_joined_as_somebody_chooses(self):
        for title, code in {"Replace loud": "return paste(heard)",
                            "Use heard if loud brings nothing": "return paste(loud or heard)",
                            "Take whichever comes first": "return paste(first(loud, heard))"}.items():
            with self.subTest(title):
                drag(self.canvas, self.find_out("heard"), self.find_in("paste", "text"))
                self.choose(self.find_menu(), title)
                self.assertEqual(self.read_body()[-1], code)
                self.window.undo()
                self.settle()

    def test_a_circle_is_refused_with_a_reason(self):
        self.canvas.choose(["loud"])
        self.window.ask_node()
        self.quick_add("shout")
        drag(self.canvas, self.find_out("shout_out"), self.find_in("loud", "text"))
        self.choose(self.find_menu(), "Replace heard")
        self.assertIn("would go in a circle", self.window.drawing.said)
        self.assertEqual(self.read_body()[0], "loud = shout(heard)")

    def test_a_picked_up_wire_that_is_dropped_nowhere_is_gone(self):
        drag(self.canvas, self.find_in("paste", "text"), self.find_in("paste", "text") + QPointF(-20, 160))
        self.settle()
        self.assertEqual(self.read_body()[-1], "return paste()")

    def test_a_dragged_node_stays_where_it_was_put_under_a_new_name_too(self):
        middle = self.find_middle("loud")
        drag(self.canvas, middle, middle + QPointF(10, 90))
        self.settle()
        place = self.canvas.places["loud"]
        self.window.rename_wire("loud", 0)
        self.answer("louder")
        self.assertEqual(self.canvas.places["louder"], place)
        self.assertEqual(self.read_body(), ["louder = shout(heard)", "return paste(louder)"])

    def test_whoever_sees_the_whole_graph_sees_it_after_a_change_too(self):
        self.window.resize(1500, 900)
        self.settle()
        place = self.canvas.to_view(self.canvas.places["return"])
        self.window.add_function("notes.py", "polish", Spot((300, 150)))
        self.settle()
        self.assertEqual(self.canvas.to_view(self.canvas.places["return"]), place)  # There is room for both.
        for name in ("shout", "polish"):  # Each of them pushes the return further away.
            self.window.add_function("notes.py", name, Spot(None, ("loud", None), ("paste", "text")))
            self.settle()
        self.assertEqual(len(self.canvas.graph.nodes), 7)
        self.assertTrue(self.canvas.shows_all())

    def test_the_menu_of_a_node_changes_its_line(self):
        id = "loud"
        for title, line in ((("If it brings nothing, use", "heard"), "loud = shout(heard) or heard"),
                            (("Stop waiting after 4 seconds",), "loud = within(shout(heard), seconds=4)"),
                            (("Duplicate",), "loud_2 = shout(heard)")):
            with self.subTest(title):
                self.choose(menus.make_node_menu(self.window, id, self.window.pos()), *title)
                self.assertIn(line, self.read_body())
                self.window.undo()
                self.settle()
        self.canvas.choose([id])
        self.choose(menus.make_node_menu(self.window, id, self.window.pos()), "Delete")
        self.assertEqual(self.read_body(), ["return paste(heard)"])

    def test_a_node_goes_into_a_wire(self):
        line = next(line for line in self.canvas.lines if line.target == "paste")
        self.choose(menus.make_wire_menu(self.window, line, self.window.pos()), "Insert node…")
        self.quick_add("triage")
        self.assertEqual(self.read_body(), ["loud = shout(heard)", "triage_1, triage_2 = triage(loud)",
                                            "return paste(triage_1)"])

    def test_arrow_keys_walk_along_the_wires(self):
        for key, id in (("<Right>", "heard"), ("<Right>", "loud"), ("<Right>", "paste"), ("<Left>", "loud")):
            press(self.canvas, key)
            self.assertEqual(self.canvas.selection, [id])
        press(self.canvas, "<Esc>")
        self.assertEqual(self.canvas.selection, [])


if __name__ == "__main__":
    unittest.main()
