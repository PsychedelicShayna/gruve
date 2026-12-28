"""Everything that somebody does on the canvas becomes a small edit of the source."""
from pathlib import Path
import unittest
from unittest.mock import patch

from .testing import WindowCase, click, drag, press, send_mouse, turn_wheel  # This skips all without Qt.

from PySide6.QtCore import QEvent, QPointF, Qt
from PySide6.QtGui import QContextMenuEvent
from PySide6.QtWidgets import QApplication

from gruve.apps.editor import neovim
from gruve.apps.editor.drive import wait
from gruve.nodes.editor import menus
from gruve.nodes.editor.canvas import READABLE, Spot
from gruve.nodes.folder import LIBRARY_FILE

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

    def open_library_menu(self, function):
        rows = self.window.library.list
        point = rows.visualItemRect(rows.findItems(f"{function}(", Qt.MatchStartsWith)[0]).center()
        click(rows.viewport(), point, Qt.RightButton)
        QApplication.sendEvent(rows.viewport(), QContextMenuEvent(QContextMenuEvent.Mouse, point,
                                                                  rows.viewport().mapToGlobal(point)))
        return self.find_menu()

    def test_the_menu_of_the_library_adds_a_function_or_shows_its_code(self):
        self.canvas.choose(["loud"])
        self.settle()
        menu = self.open_library_menu("copy")
        self.assertEqual((self.canvas.selection, self.window.source.buffer.path), (["loud"], "notes.py"))
        self.choose(menu, "Add to the graph")
        menu.close()
        self.assertIn("copy(loud)", self.read_body())
        self.choose(self.open_library_menu("ask"), "Show its code")
        editor = self.window.source.editor
        line, _ = editor.surface.find_caret_place()
        self.assertTrue(editor.read_only)
        self.assertRegex(LIBRARY_FILE.read_text(encoding="utf-8").splitlines()[line], r"def ask\(")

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
                            "Use heard, or loud if that brings nothing": "return paste(heard or loud)",
                            "Use loud, or heard if that brings nothing": "return paste(loud or heard)",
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
        self.choose(menus.make_blank_menu(self.window, Spot(None), self.window.pos()), "Show everything")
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


class View(WindowCase):
    """What there is to see of a graph that is much wider than the canvas."""

    def setUp(self):
        super().setUp()
        lines = [f"    loud_{number + 1} = shout(loud_{number})\n" for number in range(1, 9)]
        self.write("notes.py", NOTES.partition("@graph")[0] + "@graph\ndef process(heard):\n"
                   f"    loud_1 = shout(heard)\n{''.join(lines)}    return paste(loud_9)\n")
        self.start("notes.py")
        self.across, self.down = self.canvas.bars

    def test_it_begins_at_the_beginning_in_a_size_that_can_be_read(self):
        self.assertEqual(self.canvas.scale, READABLE)
        self.assertEqual((self.canvas.shows("heard"), self.canvas.shows("paste")), (True, False))
        self.assertEqual((self.across.isVisible(), self.down.isVisible()), (True, False))
        self.choose(menus.make_blank_menu(self.window, Spot(None), self.window.pos()), "Show everything")
        self.assertTrue(self.canvas.shows_all())
        self.assertLess(self.canvas.scale, READABLE)
        self.assertFalse(self.across.isVisible())

    def test_the_wheel_goes_the_only_way_there_is_and_no_further(self):
        height = self.find_middle("heard").y()
        for _ in range(60):
            turn_wheel(self.canvas, -1)
        self.assertEqual((self.canvas.shows("heard"), self.canvas.shows("return")), (False, True))
        self.assertEqual(self.find_middle("heard").y(), height)
        self.assertTrue(self.canvas.is_settled())
        self.assertEqual(self.across.value(), self.across.maximum())
        self.across.setValue(0)
        self.assertTrue(self.canvas.shows("heard"))

    def test_the_view_stays_where_somebody_works(self):
        self.canvas.select(["loud_6"])
        origin = self.canvas.origin
        self.assertTrue(self.canvas.shows("loud_6"))
        self.window.buffers.edit("notes.py", lambda text: text.replace("loud_3", "loud_z"))
        self.settle()
        self.assertEqual(self.canvas.origin, origin)
        self.window.trying.run()
        wait(lambda: self.window.trying.done, what="the run")
        self.settle()
        self.assertEqual(self.canvas.origin, origin)
        self.canvas.select([])
        self.window.buffers.edit("notes.py", lambda text: f"import words\n{text}")
        self.settle()
        self.find_widget("Problem")  # It takes some of the height.
        self.assertEqual(self.canvas.origin.x(), origin.x())
        self.window.bench.node_chosen.emit("paste")
        self.assertTrue(self.canvas.shows("paste"))
        self.wiring.delete(["loud_7", "loud_8", "loud_9"])
        self.settle()
        self.assertTrue(self.canvas.is_settled())  # No empty space is left where they were.

    def test_what_is_dragged_to_an_edge_takes_the_view_along(self):
        start, edge = self.find_out("heard"), QPointF(self.canvas.width() - 4, 200)
        send_mouse(self.canvas, QEvent.MouseButtonPress, start)
        send_mouse(self.canvas, QEvent.MouseMove, edge)
        wait(lambda: self.canvas.shows("return"), what="the end of the graph")
        self.assertEqual(self.canvas.pull["free"], self.canvas.to_scene(edge))
        send_mouse(self.canvas, QEvent.MouseMove, self.find_in("loud_9", "text"))
        send_mouse(self.canvas, QEvent.MouseButtonRelease, self.find_in("loud_9", "text"), held=Qt.NoButton)
        self.choose(self.find_menu(), "Replace loud_8")
        self.assertIn("loud_9 = shout(heard)", self.read_body())


if __name__ == "__main__":
    unittest.main()
