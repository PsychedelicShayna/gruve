"""The visual editor, used with the mouse and the sidebar, without a display, the network or a key."""
import asyncio
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
    from PySide6.QtGui import QContextMenuEvent, QMouseEvent, QWheelEvent
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QAbstractButton, QApplication, QCheckBox, QLineEdit
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from ...nodes import Effort, Method, compiler, mine, presets, store
from ...nodes.graph import BACK, INTO, Link, Result
from ...nodes.spec import NodeProblem
from . import graph_menus
from .theme import Elided
from .visual_editor import VisualEditor

TURNS = "list[dict[str, str]]"
COCONUT = unittest.skipIf(compiler.interpreter() is None, "Coconut is not installed")


def titles(groups):
    return [item.title for group in groups for item in group if item]


def wheel(view, pos, turn):
    """Turn the wheel over one place of the view."""
    view.wheelEvent(QWheelEvent(pos, view.viewport().mapToGlobal(pos), QPoint(), QPoint(0, turn), Qt.NoButton, Qt.NoModifier, Qt.NoScrollPhase, False))


def zooms_in_place(test, view):
    """Zoom here and there, before and after the view is moved with the mouse. Nothing may jump."""
    place = lambda pos: view.viewportTransform().inverted()[0].map(pos)  # noqa: E731
    for at, turn, drag in ((QPointF(200, 150), 360, None), (QPointF(700, 420), 120, None), (QPointF(400, 300), 240, (-300, 90)),
                           (QPointF(650, 90), -480, None), (QPointF(120, 380), -2400, (210, -160)), (QPointF(500, 200), 3000, None)):
        if drag:  # It ends where the wheel is turned next, without another move of the mouse.
            end, start = at.toPoint(), at.toPoint() - QPoint(*drag)
            QTest.mousePress(view.viewport(), Qt.MiddleButton, pos=start)
            for where in (start + (end - start) / 2, end):
                view.mouseMoveEvent(QMouseEvent(QEvent.MouseMove, QPointF(where), view.viewport().mapToGlobal(QPointF(where)),
                                                Qt.NoButton, Qt.MiddleButton, Qt.NoModifier))
            QTest.mouseRelease(view.viewport(), Qt.MiddleButton, pos=end)
        before, scale = place(at), view.transform().m11()
        wheel(view, at, turn)
        test.assertNotEqual(view.transform().m11(), scale)
        away = view.viewportTransform().map(before) - at
        test.assertLessEqual(max(abs(away.x()), abs(away.y())), 1, (at, turn, drag))


class Window(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.addCleanup(setattr, mine, "_folder", None)
        self.presets = self.root / "presets"
        self.presets.mkdir()
        self.enterContext(patch("gruve.apps.controls.model_list.Lister.ask", lambda *_, **__: None))
        self.editor = e = VisualEditor(self.presets)
        self.addCleanup(self.close)
        e.resize(1500, 900)
        e.show()
        e.show_document(store.Document(self.presets / "journal" / store.ENTRY, store.Graph(), store.catalogue()))
        self.settle()

    def close(self):
        self.editor.close()
        self.editor.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def settle(self, wait=0):
        self.app.processEvents()
        if wait:
            QTest.qWait(wait)

    # What a hand does ------------------------------------------------------------------------

    def add(self, kind, x, y, **values):
        self.editor.add(kind, QPointF(x, y))
        name = self.editor.selection[0]
        for key, value in values.items():
            self.editor.alter(self.editor.graph.set(name, key, value, self.editor.specs))
        self.settle()
        return name

    def spot(self, name, key, out):
        canvas = self.editor.canvas
        item = canvas.items_by[name]
        plug = next(p for p in item.plugs if p.key == key and p.out == out)
        return canvas.mapFromScene(item.pos() + plug.at)

    def head(self, name):
        canvas = self.editor.canvas
        item = canvas.items_by[name]
        return canvas.mapFromScene(item.pos() + QPointF(item.width / 2, 14))

    def wire(self, source, out, target, key):
        self.editor.canvas.fit()
        view, start, end = self.editor.canvas.viewport(), self.spot(source, out, True), self.spot(target, key, False)
        for kind, button, held, at in (
                (QEvent.MouseButtonPress, Qt.LeftButton, Qt.LeftButton, start),
                *((QEvent.MouseMove, Qt.NoButton, Qt.LeftButton, start + (end - start) * step / 4) for step in range(1, 5)),
                (QEvent.MouseButtonRelease, Qt.LeftButton, Qt.NoButton, end)):
            self.app.sendEvent(view, QMouseEvent(kind, QPointF(at), QPointF(view.mapToGlobal(at)), button, held, Qt.NoModifier))
        self.settle()

    def click(self, name, button=Qt.LeftButton):
        QTest.mouseClick(self.editor.canvas.viewport(), button, Qt.NoModifier, self.head(name))
        self.settle()

    def press(self, name):
        found = [w for w in self.editor.properties.findChildren(QAbstractButton) if w.isVisible() and w.accessibleName() == name]
        self.assertEqual(len(found), 1, name)
        QTest.mouseClick(found[0], Qt.LeftButton)
        self.settle()

    def write(self, name, text):
        found = next(w for w in self.editor.findChildren(QLineEdit) if w.isVisible() and w.accessibleName() == name)
        found.setFocus()
        found.selectAll()
        QTest.keyClicks(found, text)
        QTest.keyClick(found, Qt.Key_Return)
        self.settle()

    def menu(self, position):
        """The menu that a right click opens here, as its titles."""
        with patch.object(graph_menus, "show") as show:
            view = self.editor.canvas.viewport()
            self.app.sendEvent(view, QContextMenuEvent(QContextMenuEvent.Mouse, position, view.mapToGlobal(position)))
        self.assertTrue(show.called)
        return show.call_args.args[1]

    def choose(self, groups, title):
        next(item for group in groups for item in group if item and item.title == title).run()
        self.settle()

    # Tests -----------------------------------------------------------------------------------

    def test_zooming_keeps_the_place_under_the_mouse_wherever_the_view_was_moved(self):
        e, canvas = self.editor, self.editor.canvas
        for index, kind in enumerate(("strip", "wrap_tag", "ask", "paste")):
            self.add(kind, index * 260, index % 2 * 220)
        zooms_in_place(self, canvas)
        name = e.graph.boxes[0].name
        canvas.take((name, "text", True))
        canvas.aim(QPoint(300, 300))
        wheel(canvas, QPointF(300, 300), 240)
        self.assertEqual(canvas.mapFromScene(canvas.ghost.path().currentPosition()), QPoint(300, 300))

    def test_a_wire_is_dragged_and_one_that_does_not_fit_is_refused(self):
        e = self.editor
        loaded, said = self.add("load_json", 0, 200), self.add("append_user", 420, 0)
        self.wire(INTO, "transcript", said, "text")
        self.assertIn(Link(INTO, "transcript"), e.graph.names[said].wires)
        self.wire(loaded, "value", said, "conversation")
        self.assertEqual(e.graph.names[said].wires, (Link(loaded, "value"), Link(INTO, "transcript")))
        pasted, before = self.add("paste", 800, 300), e.graph
        self.wire(loaded, "value", pasted, "content")
        self.assertEqual(e.graph, before)
        self.assertIn(TURNS, e.board.message.text())
        self.assertIn("takes str", e.board.message.text())
        e.step_back()
        self.assertNotIn(pasted, e.graph.names)
        e.step_forward()
        self.assertIn(pasted, e.graph.names)

    def test_a_property_is_an_input_and_a_value_again(self):
        e = self.editor
        field = self.add("get_field", 300, 0)
        e.alter(e.graph.set(field, "field", "content", e.specs))
        plugs = lambda: [p.key for p in e.canvas.items_by[field].plugs if not p.out]
        self.assertNotIn("field", plugs())
        self.press("Field · Input")
        self.assertIn("field", plugs())
        self.assertIn((field, "field"), e.typing.problems)
        value = self.add("text", 0, 200, value="content")
        self.wire(value, "text", field, "field")
        self.assertEqual(e.graph.names[field].dynamic, {"field": Link(value, "text")})
        self.assertNotIn((field, "field"), e.typing.problems)
        self.click(field)
        self.press("Field · Value")
        self.assertNotIn("field", plugs())
        self.assertEqual(e.graph.names[field].values["field"], "content")

    def test_a_preset_is_saved_and_put_on_another_node(self):
        e = self.editor
        one = self.add("endpoint", 0, 0, model="claude-haiku-5-5", reasoning=Effort.HIGH, max_tokens=2000)
        e.switch(one, "max_tokens", True)
        e.keep_preset(one, "Careful")
        two = self.add("endpoint", 0, 300)
        self.assertNotEqual(e.graph.names[two].values.get("model"), "claude-haiku-5-5")
        menu = e.preset_menu(two)
        self.choose(menu, "Careful")
        self.assertEqual(e.graph.names[two].values["model"], "claude-haiku-5-5")
        self.assertEqual(e.graph.names[two].values["reasoning"], Effort.HIGH)
        self.assertEqual(e.graph.names[two].dynamic, {"max_tokens": None})
        self.assertTrue(e.canvas.hasFocus() or not e.isActiveWindow())  # So that Delete means the node.
        self.assertNotIn("Careful", store.source(e.doc))  # The code has the values and never a preset.
        e.forget_preset(two, "Careful")
        self.assertEqual(presets.names("endpoint"), [])

    def test_a_ticked_input_comes_out_again(self):
        e = self.editor
        said = self.add("append_user", 300, 0)
        tick = next(w for w in e.properties.findChildren(QCheckBox) if w.accessibleName() == "Pass text through")
        QTest.mouseClick(tick, Qt.LeftButton)
        self.settle()
        self.assertEqual(e.graph.names[said].keep, ("text",))
        pasted = self.add("paste", 700, 0)
        self.wire(said, "text", pasted, "content")
        self.assertEqual(e.graph.names[pasted].wires, (Link(said, "text"),))

    def test_a_click_shows_a_card_and_a_double_click_goes_inside(self):
        e = self.editor
        pasted = self.add("paste", 400, 0)
        e.canvas.fit()
        e.canvas.choose()
        self.click(pasted)
        self.assertTrue(e.canvas.card.isVisible())
        self.assertEqual(e.canvas.card.title.text(), "Paste")
        self.assertEqual(e.selection, [pasted])
        self.assertEqual((e.board.pages.currentIndex(), len(e.levels)), (0, 1))  # Nothing opened.
        QTest.mouseDClick(e.canvas.viewport(), Qt.LeftButton, Qt.NoModifier, self.head(pasted))
        self.settle()
        self.assertEqual(e.board.pages.currentIndex(), 1)
        self.assertIn("content: str -> None", e.board.source.toPlainText())
        self.assertTrue(e.board.source.isReadOnly())
        e.leave()
        self.assertEqual(e.board.pages.currentIndex(), 0)

    def test_a_right_click_offers_what_can_be_done_there(self):
        e = self.editor
        said = self.add("append_user", 420, 0)
        self.wire(INTO, "transcript", said, "text")
        e.canvas.fit()
        node = self.menu(self.head(said))
        for title in ("Show definition", "Pass inputs through", "Duplicate", "Remove"):
            self.assertIn(title, titles(node))
        self.assertIn("Add a node that gives this…", titles(self.menu(self.spot(said, "conversation", False))))
        a, b = self.spot(INTO, "transcript", True), self.spot(said, "text", False)
        wire = self.menu((a + b) / 2)
        self.assertIn("Insert a node here…", titles(wire))
        self.assertIn("Find a node…", titles(self.menu(QPoint(8, e.canvas.viewport().height() - 8))))
        self.choose(wire, "Insert a node here…")
        offered = {e.finder.list.item(i).text() for i in range(e.finder.list.count())}
        self.assertIn("Strip", offered)
        self.assertNotIn("Load JSON", offered)
        e.finder.chosen.emit("strip")
        self.settle()
        middle = e.graph.names[said].wires[1].box
        self.assertEqual(e.graph.names[middle].type, "strip")
        self.assertGreater(e.doc.places[middle][0], e.doc.places[INTO][0])
        self.assertGreater(e.doc.places[said][0], e.doc.places[middle][0])

    def test_a_node_is_chosen_as_a_property_of_another(self):
        e = self.editor
        each = self.add("for_each", 300, 0)
        self.assertEqual(e.typing.problems[each, "node"], "Choose which node to run.")
        choice = e.properties.fields["node"]
        self.assertGreater(choice.findText("strip"), -1)
        self.assertEqual(choice.findText("fastest"), -1)  # It needs its inputs while they arrive.
        choice.setCurrentIndex(choice.findText("length"))
        self.settle()
        self.assertEqual(e.graph.names[each].values, {"node": "length", "type": "list[int]"})
        self.assertNotIn((each, "node"), e.typing.problems)
        self.assertEqual(e.typing.carries[Link(each, "items")], "list[int]")
        choice.setCurrentIndex(choice.findText("filter_items"))  # It has two outputs, and both are lists.
        self.assertEqual(e.graph.names[each].values["type"], "list[dict[str, list[Any]]]")
        e.step_back()
        self.assertEqual(e.graph.names[each].values.get("node", ""), "")

    def test_no_letter_is_lost_while_a_field_changes_what_is_wrong(self):
        e = self.editor
        each = self.add("for_each", 300, 0)
        for key, said in (("node", "length"), ("type", "list[dict[str, int]]")):
            field = e.properties.fields[key]
            field.lineEdit().setFocus()
            field.lineEdit().selectAll()
            for letter in said:
                QTest.keyClicks(field.lineEdit(), letter)
                self.assertIs(e.properties.fields[key], field, "The sidebar was built again under the hand.")
            self.assertEqual(e.graph.names[each].values[key], said)
        shown = [w.full for w in e.properties.findChildren(Elided) if w.isVisible()]
        self.assertIn("list[dict[str, int]]", shown)
        self.assertNotIn((each, "node"), e.typing.problems)

    @COCONUT
    def test_a_node_of_your_own_goes_inside_another_and_that_one_inside_a_third(self):
        e = self.editor

        def fresh(name, kind, *wires):
            e.new_node(QPointF(300, 200))
            e.ask.field.setText(name)
            e.ask.submit()
            self.assertEqual(e.doc.title, name)
            inner = self.add(kind, 350, 0)
            self.wire(INTO, "text", inner, e.sockets(inner)[0].key)
            outs = [out.key for out in e.graph.outputs(inner, e.specs)]
            e.connected(Link(inner, outs[0]), BACK, "result")
            e.connected(Link(inner, outs[1]) if len(outs) > 1 else Link(INTO, "text"), BACK, "+")
            self.assertEqual(e.typing.problems, {})
            e.leave()
            self.settle()
            self.assertEqual(e.at, 0)
            return e.selection[0]

        fresh("tidy", "strip")
        with self.assertRaises(NodeProblem):  # Its name is taken from now on.
            store.create_node("tidy")
        fresh("middle", "tidy")
        used = fresh("outer", "middle")
        self.assertEqual(e.graph.names[used].type, "outer")
        self.assertEqual(asyncio.run(mine.find("outer")("  hey ")), dict(zip(
            [out.key for out in e.graph.outputs(used, e.specs)], ("hey", "  hey "))))
        for inside in ("outer", "middle", "tidy"):  # And the way back in, one double click at a time.
            e.enter(next(name for name, box in e.graph.names.items() if box.type == inside))
            self.assertEqual(e.doc.title, inside)
        e.leave(0)
        self.assertEqual(e.at, 0)

    @COCONUT
    def test_a_built_in_node_made_of_nodes_opens_and_can_become_your_own(self):
        e = self.editor
        used = self.add("rewrite", 300, 0)
        e.enter(used)
        self.assertEqual((e.board.pages.currentIndex(), len(e.levels), e.doc.title), (0, 2, "rewrite"))  # A graph, not source.
        self.assertIn("ask", {box.type for box in e.graph.boxes})
        before = e.graph
        e.canvas.choose(next(name for name, box in e.graph.names.items() if box.type == "strip"))
        e.remove()
        self.assertEqual(e.graph, before)
        self.assertIn("built in", e.board.message.text())
        self.assertEqual((e.save_button.text(), e.unsaved()), ("Make it your own", ["journal"]))
        e.leave()
        self.assertEqual((e.at, e.graph.names[used].type), (0, "rewrite"))
        self.assertFalse((mine.folder() / ".built-in").exists())
        e.enter(used)
        e.save_button.click()
        e.ask.field.setText("polish")
        e.ask.submit()
        self.settle()
        self.assertEqual((e.doc.title, e.level.readonly), ("polish", False))
        e.alter(e.graph.set_results([*e.graph.results, Result("first", Link(INTO, "text"))]))
        e.leave()
        self.assertEqual(e.graph.names[used].type, "polish")
        self.assertEqual([out.key for out in e.graph.outputs(used, e.specs)], ["text", "first"])

    def test_nodes_with_another_between_them_are_not_packed(self):
        e = self.editor
        one, two, end = self.add("strip", 300, 0), self.add("change_case", 600, 0), self.add("length", 900, 0)
        for source, target in ((INTO, one), (one, two), (two, end)):
            self.wire(source, e.graph.outputs(source, e.specs)[0].key, target, "text")
        before, e.level.selection = e.graph, [one, end]
        e.pack()
        self.assertFalse(e.ask.isVisible())
        self.assertIn(f"{two} stands between", e.board.message.text())
        self.assertEqual((e.graph, list((self.root / "nodes").glob("*"))), (before, []))

    @COCONUT
    def test_undo_goes_back_to_what_was_saved(self):
        e = self.editor
        words = self.add("text", 300, 0)

        def write(said):
            e.alter(e.graph.set(words, "value", said, e.specs), key=(words, "value"))
        write("one")
        write("one two")
        self.assertTrue(e.save())
        write("later")
        e.step_back()
        self.assertEqual(e.graph.names[words].values, {"value": "one two"})
        self.assertFalse(e.dirty())
        e.step_back()  # What was typed before it is one step.
        self.assertNotIn("value", e.graph.names[words].values)

    @COCONUT
    def test_an_input_that_may_be_missing_can_stand_first(self):
        e = self.editor
        e.new_node()
        e.ask.field.setText("greet")
        e.ask.submit()
        e.canvas.choose(INTO)
        QTest.mouseClick(e.properties.fields["maybe 0"], Qt.LeftButton)
        self.settle()
        QTest.mouseClick(e.properties.fields["add"], Qt.LeftButton)
        self.settle()
        e.connected(Link(INTO, "value"), BACK, "result")
        self.assertTrue(e.save(), e.board.message.text())
        self.assertIn("def greet(text: str | None, value: str)", e.doc.text)

    @COCONUT
    def test_text_that_was_typed_into_a_file_is_never_lost(self):
        e, sheet = self.editor, self.editor.board.sheet
        for name in ("one", "two"):
            store.create(self.presets, name)
        prompt = self.presets / "one/prompt.md"
        ways = {"another graph": lambda: e.open(self.presets / "two"), "a definition": lambda: e.open_kind(e.specs["paste"]),
                "another file": lambda: e.edit_file("other.md"), "save": e.save, "back": e.leave}
        for count, (way, go) in enumerate(ways.items()):
            e.open(self.presets / "one")
            e.edit_file("prompt.md")
            sheet.text.setPlainText(f"draft {count}")
            self.assertEqual(e.unsaved(), ["journal", "prompt.md"])
            go()
            self.assertEqual(prompt.read_text(), f"draft {count}", way)
            self.assertEqual(e.unsaved(), ["journal"])
        e.edit_file("prompt.md")
        sheet.text.setPlainText("no room")
        with patch.object(mine, "put", side_effect=OSError(28, "No space left on device")):
            e.leave()
            self.assertIn("prompt.md could not be saved: No space left", e.board.message.text())
            self.assertEqual((e.board.pages.currentWidget(), sheet.text.toPlainText()), (sheet, "no room"))
        e.leave()
        self.assertEqual(prompt.read_text(), "no room")

    @COCONUT
    def test_a_node_that_is_not_saved_yet_keeps_its_name(self):
        e = self.editor
        e.new_node()
        e.ask.field.setText("tidy")
        e.ask.submit()
        e.new_node()
        e.ask.field.setText("tidy")
        e.ask.submit()
        self.assertTrue(e.ask.isVisible())
        self.assertIn("already open", e.ask.note.text())
        self.assertEqual(len(e.levels), 2)

    @COCONUT
    def test_a_graph_is_saved_as_coconut_and_opens_unchanged(self):
        e = self.editor
        cleaned, pasted = self.add("strip", 300, 0), self.add("paste", 600, 0, method=Method.CTRL_SHIFT_V)
        self.wire(INTO, "transcript", cleaned, "text")
        self.wire(cleaned, "text", pasted, "content")
        self.assertTrue(e.save())
        self.assertFalse(e.dirty())
        self.assertIn("transcript |> strip |> paste$(method=Method.CTRL_SHIFT_V)", e.doc.path.read_text())
        places = {name: (round(x, 1), round(y, 1)) for name, (x, y) in e.doc.places.items()}
        other = VisualEditor(self.presets)
        self.addCleanup(other.deleteLater)
        other.open(e.doc.path.parent)
        self.assertEqual(store.source(other.doc), store.source(e.doc))
        self.assertEqual(other.doc.places, places)
        self.assertFalse(other.dirty())

    @COCONUT
    def test_a_graph_opens_without_a_node_that_is_gone(self):
        e = self.editor
        doc = store.create_node("tidy")
        graph, box = doc.graph.add(doc.specs["strip"])
        doc.graph = graph.connect(Link(INTO, "text"), box, "text", doc.specs).set_results([Result("clean", Link(box, "text"))])
        store.save(doc)
        e.specs_again()
        used, pasted = self.add("tidy", 300, 0), self.add("paste", 600, 0)
        self.wire(INTO, "transcript", used, "text")
        self.wire(used, "clean", pasted, "content")
        self.assertTrue(e.save())
        with patch.object(e, "say") as say:
            e.trash(e.specs["tidy"])
        self.assertIn("used in journal", say.call_args.args[0])
        doc.path.unlink()
        doc.path.with_suffix(".py").unlink()
        e.specs_again()  # It went while the graph was open.
        e.refresh()
        self.assertIn("no node named tidy", e.typing.problems[used, ""])
        self.assertEqual(e.graph.names[pasted].wires, (Link(used, "clean"),))
        other = VisualEditor(self.presets)  # And it is gone when the graph is opened.
        self.addCleanup(other.deleteLater)
        other.resize(1500, 900)
        other.open(e.doc.path.parent)
        self.assertIn("no node named tidy", " ".join(other.typing.problems.values()))
        self.assertNotIn("tidy", {spec.id for spec in other.offered()})
        other.canvas.choose(next(name for name, box in other.graph.names.items() if box.type == "tidy"))
        other.remove()
        self.assertTrue(other.save())
        self.assertNotIn("tidy", other.doc.path.read_text())


if __name__ == "__main__":
    unittest.main()
