"""Files, runs, and leaving: what the window does around the graph."""
import json
from pathlib import Path
import unittest

from .testing import WindowCase  # This skips all tests where there is no Qt.

from PySide6.QtCore import QPoint
from PySide6.QtWidgets import QLineEdit, QPlainTextEdit

from gruve.apps.editor.drive import wait
from gruve.core.process import birth
from gruve.nodes.editor import menus
from gruve.nodes.editor.tree import Row
from gruve.nodes.editor.uimap import UiMap
from gruve.nodes.folder import find_examples

NOTES = '''\
from gruve.nodes import *
from shared.text import tidy


@graph
def polish(text):
    append(text, "log.md")
    return text


@graph
def process(heard):
    tidied = tidy(heard)
    polished = polish(tidied)
    return paste(polished)
'''


class FilesCase(WindowCase):
    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)
        self.write("shared/text.py", "def tidy(text):\n    return text.strip()\n")
        self.start("notes.py")
        self.filing = self.window.filing

    def read_saved(self, path):
        return (self.home / path).read_text(encoding="utf-8")

    def list_problems(self):
        """What the window says about each node and each file that cannot work, and under '' about the graph."""
        state, things = self.window.describe()
        found = {thing["name"]: thing["problem"] for _, thing in things if thing.get("problem")}
        return found | ({"": state["problem"]} if state["problem"] else {})


class Files(FilesCase):
    def test_a_file_that_moves_takes_its_users_with_it_saved_or_not(self):
        self.type("gg/tidied = <CR>ohello = heard.upper()<Esc>")
        self.filing.rename(Row("file", "shared/text.py"))
        self.answer("words/clean")
        self.assertIn("from words.clean import tidy", self.read())
        self.assertIn("hello = heard.upper()", self.read())
        self.assertIn("from words.clean import tidy", self.read_saved("notes.py"))
        self.assertNotIn("hello", self.read_saved("notes.py"))
        self.assertEqual(self.window.buffers.find_changed(), ["notes.py"])
        self.assertEqual(self.window.conflicts, {})
        self.assertEqual(self.canvas.looks["tidied"].kind, "function")

    def test_the_open_file_can_be_renamed_itself(self):
        self.window.bench.words.setPlainText("some words")
        self.filing.rename(Row("file", "notes.py"))
        self.answer("ideas")
        self.assertEqual((self.wiring.file, self.window.source.buffer.path), ("ideas.py", "ideas.py"))
        self.assertEqual(self.window.bench.words.toPlainText(), "some words")
        self.type("Go# more<Esc>")
        self.window.save()
        self.settle()
        self.assertTrue(self.read_saved("ideas.py").endswith("# more\n"))
        self.assertFalse((self.home / "notes.py").exists())

    def test_a_function_gets_another_name_in_every_file(self):
        self.filing.rename(Row("function", "shared/text.py", "tidy"))
        self.answer("clean")
        self.assertEqual(self.read("shared/text.py"), "def clean(text):\n    return text.strip()\n")
        self.assertIn("from shared.text import clean", self.read())
        self.assertIn("tidied = clean(heard)", self.read_body())
        self.assertCountEqual(self.window.buffers.find_changed(), ["notes.py", "shared/text.py"])

    def test_something_deleted_can_come_back(self):
        self.filing.delete(Row("file", "shared/text.py"))
        self.assertIn("notes.py, line 2: from shared.text import tidy", self.read_label("Details"))
        self.push("Delete")
        self.assertFalse((self.home / "shared/text.py").exists())
        self.assertEqual(self.canvas.looks["tidied"].kind, "unknown")
        why = "there is no shared/text.py."
        self.assertEqual(self.list_problems(), {"tidied": why, "notes.py": f"Line 2: {why}", "": f"Line 2: {why}"})
        self.assertFalse(self.canvas.is_old)
        self.choose(menus.make_tree_menu(self.window, None), "Restore deleted",
                    self.filing.describe_deleted(self.window.folder.find_deleted()[0]))
        self.assertEqual(self.read_saved("shared/text.py"), "def tidy(text):\n    return text.strip()\n")
        self.assertEqual(self.canvas.looks["tidied"].kind, "function")
        self.assertEqual(self.list_problems(), {})

    def test_a_mistake_in_another_file_is_said_with_its_place(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("Ox = (<Esc>")
        said = "line 2: '(' was never closed."
        self.assertEqual(self.list_problems(), {"shared/text.py": said.capitalize(), "": f"shared/text.py, {said}",
                                                "notes.py": f"shared/text.py, {said}"})
        self.window.show_source("notes.py", 1)
        self.find_widget("Problem").click()
        self.settle()
        self.assertEqual(self.window.source.buffer.path, "shared/text.py")

    def test_the_menu_of_a_file_makes_new_things_in_it(self):
        self.choose(menus.make_tree_menu(self.window, Row("file", "shared/text.py")), "New graph…")
        self.answer("both")
        self.assertIn("@graph\ndef both(text):\n    return text\n", self.read("shared/text.py"))
        self.assertEqual((self.wiring.file, self.wiring.name), ("shared/text.py", "both"))
        self.choose(menus.make_tree_menu(self.window, Row("folder", "shared")), "New functions file…")
        self.answer("more")
        self.assertTrue((self.home / "shared/more.py").is_file())

    def test_an_example_is_ready_to_run(self):
        for menu in (menus.make_new_menu(self.window), menus.make_tree_menu(self.window, None)):
            with self.subTest(menu.actions()[0].text()):
                self.choose(menu, "Examples", "Names spelled right")
        self.assertEqual((self.wiring.file, self.wiring.problem), ("names_spelled_right_2.py", None))
        self.assertTrue((self.home / "names.txt").is_file())
        self.push("Run")
        wait(lambda: self.window.trying.done, what="the run")
        self.settle()
        self.assertEqual(self.window.bench.rows[-1],
                         ("would paste", "I opened GRUVE in Neovim and looked at the JSON"))

    def test_w_in_the_source_saves_that_file_and_says_so(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("A  # done<Esc>")
        self.wiring.move({"tidied": (0, 90)})
        self.settle()
        self.type(":w<CR>")
        wait(lambda: self.window.drawing.said == "Saved shared/text.py.", what="saving")
        self.assertIn("# done", self.read_saved("shared/text.py"))
        self.assertEqual(self.window.buffers.find_changed(), ["notes.py"])

    def add_outside(self, path, line):
        """Another program adds a line to an open file. Wait until the window shows that."""
        with open(self.home / path, "a", encoding="utf-8") as file:
            file.write(f"{line}\n")
        wait(lambda: line in self.window.buffers.open_ones[path].text, what=f"{line} in {path}")
        self.settle()

    def test_a_change_from_outside_is_seen_in_a_file_that_was_only_opened(self):
        self.add_outside("notes.py", "# one")
        self.window.open_file("shared/text.py")
        self.add_outside("shared/text.py", "# two")
        self.add_outside("notes.py", "# three")
        self.assertEqual(self.window.buffers.find_changed(), [])

    def test_a_change_from_outside_is_seen_in_a_file_that_is_only_used(self):
        self.window.trying.run()
        wait(lambda: self.window.trying.done, what="the run")
        self.settle()
        self.assertNotIn("shared/text.py", self.window.buffers.open_ones)
        self.assertFalse(self.canvas.is_stale)
        with open(self.home / "shared/text.py", "w", encoding="utf-8") as file:
            file.write("def trim(text):\n    return text.strip()\n")
        wait(lambda: self.canvas.looks["tidied"].problem == "shared/text.py has no `tidy`.", what="the mark")
        self.assertTrue(self.canvas.is_stale)

    def test_a_change_from_outside_is_seen_after_a_save(self):
        with open(self.home / "notes.py"):  # Pyright keeps the files that it began with, too.
            self.type("Go# mine<Esc>")
            self.window.save()
            self.settle()
            self.add_outside("notes.py", "# theirs")
        self.assertEqual(self.window.conflicts, {})

    def test_a_change_from_outside_is_seen_after_files_moved_and_came_back(self):
        self.write("more.py", "def more(text):\n    return text\n")
        self.window.open_file("shared/text.py")
        self.filing.rename(Row("file", "shared/text.py"))
        self.answer("words")
        self.filing.move_into("words.py", "shared")
        self.settle()
        self.filing.delete(Row("file", "more.py"))
        self.filing.restore(self.window.folder.find_deleted()[0])
        self.settle()
        for path in ("notes.py", "shared/words.py", "more.py"):
            for line in ("# one", "# two"):
                with self.subTest(path=path, line=line):
                    self.add_outside(path, line)

    def test_a_change_from_outside_waits_if_there_are_changes_here(self):
        self.type("gg/log<CR>ciwmine<Esc>")
        self.write("notes.py", NOTES.replace("log.md", "theirs.md"))
        wait(lambda: self.window.conflicts, what="the other text")
        self.settle()
        self.assertIn("mine.md", self.read())
        self.assertIn("changed outside", self.read_label("File warning"))
        self.push("Keep mine")
        self.window.save()
        self.settle()
        self.assertIn("mine.md", self.read_saved("notes.py"))


class Runs(FilesCase):
    def test_run_distinguishes_real_python_from_previewed_actions(self):
        self.assertIn("send text", self.read_label("Run notice"))
        self.assertIn("write files", self.find_widget("Run").toolTip())
        self.write("probe.py", """from pathlib import Path
from gruve.nodes import *

def remember(text):
    Path("ordinary.txt").write_text(text)
    return text

@graph
def process(heard):
    kept = remember(heard)
    append(kept, "preview.txt")
    return paste(kept)
""")
        self.window.open_file("probe.py")
        self.settle()
        rows = self.try_words("local")
        self.assertEqual(self.read_saved("ordinary.txt"), "local")
        self.assertFalse((self.home / "preview.txt").exists())
        self.assertEqual(rows["would paste"], "local")
        self.assertIn("@effect", self.read_label("Result note"))
        self.assertIn("send text", self.read_label("Run notice"))

    def try_words(self, words):
        self.window.bench.words.setPlainText(words)
        self.window.trying.run()
        wait(lambda: self.window.trying.done, what="the run")
        self.settle()
        return dict(self.window.bench.rows)

    def test_a_run_uses_what_is_on_the_screen_and_only_names_effects(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("cctext = text.strip()<CR>return text.upper()<Esc>")
        rows = self.try_words("  hello ")
        self.assertEqual(rows["tidied"], "HELLO")
        self.assertEqual((rows["would append"], rows["would paste"]), ("HELLO → log.md", "HELLO"))
        self.assertFalse((self.home / "log.md").exists())
        self.assertNotIn("upper", self.read_saved("shared/text.py"))
        self.assertEqual(self.canvas.results["tidied"].text, "HELLO")

    def test_results_say_everything_once(self):
        self.window.filing.add_example(next(one for one in find_examples() if one.title == "Dictate a list"))
        self.settle()
        self.try_words("list milk next bread")
        self.assertEqual(self.window.bench.rows, [
            ("heard", "list milk next bread"), ("things", "['milk', 'bread']"), ("words", "nothing went this way"),
            ("polished", "['Milk', 'Bread']"), ("bullets", "['- Milk', '- Bread']"), ("sentence", "not needed"),
            ("or", "['- Milk', '- Bread']"), ("would paste", "- Milk\n- Bread")])

    def test_effects_are_told_in_the_order_of_the_graph(self):
        self.window.filing.add_example(next(one for one in find_examples() if one.title == "Notes to a file"))
        self.settle()
        self.try_words("note buy milk")
        self.assertEqual([title for title, _ in self.window.bench.rows], [
            "heard", "note", "words", "line", "paste", "would append", "would notify", "would paste"])

    def test_the_graph_inside_shows_its_own_part_of_the_run(self):
        self.try_words("hello")
        self.window.open_node("polished")
        self.settle()
        self.assertEqual({id: result.text for id, result in self.canvas.results.items()},
                         {"text": "hello", "append": "hello", "return": "hello"})
        self.assertIn(("would paste", "hello"), self.window.bench.rows)

    def test_results_say_when_they_are_from_before_a_change(self):
        self.try_words("hello")
        self.wiring.move({"tidied": (100, 100)})  # That changes nothing about the run.
        self.settle()
        self.assertFalse(self.canvas.is_stale)
        self.canvas.choose(["tidied"])
        self.window.wiring.delete(["tidied"])
        self.settle()
        self.assertTrue(self.canvas.is_stale)
        self.assertIn("before the last change", self.read_label("Result note"))
        self.window.undo()
        self.settle()
        self.assertFalse(self.canvas.is_stale)

    def test_a_failure_leads_to_its_line(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("ccreturn text.stripe()<Esc>")
        rows = self.try_words("hello")
        self.assertEqual(rows["failed"],
                         "shared/text.py, line 2: AttributeError: 'Value' object has no attribute 'stripe'")
        self.canvas.choose(["paste"])
        self.settle()
        self.window.bench.place_chosen.emit("shared/text.py", 2)
        self.settle()
        self.assertEqual(self.window.source.buffer.path, "shared/text.py")
        self.assertEqual(self.canvas.selection, ["tidied"])

    def test_a_run_can_be_stopped(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("cc__import__('time').sleep(60)<Esc>")
        self.window.bench.words.setPlainText("hello")
        self.push("Run")
        wait(lambda: "tidied" in self.window.trying.events, what="the node")
        self.assertEqual(self.find_widget("Run").text(), "Stop")
        self.push("Run")
        self.assertEqual(self.read_label("Result note"), "Stopped.")
        self.assertEqual(self.canvas.results["tidied"].state, "cancelled")
        self.assertEqual(self.find_widget("Run").text(), "Run")

    def test_stopping_a_run_ends_what_its_nodes_started(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("cc__import__('subprocess').run(['sleep', '60'])<Esc>")
        self.push("Run")
        worker = self.window.trying.runner.worker

        def find_programs():
            return [int(number) for place in Path(f"/proc/{worker.pid}/task").glob("*/children")
                    for number in place.read_text().split()]
        wait(find_programs, what="the program")
        program, = find_programs()
        self.push("Run")
        wait(lambda: birth(program) is None and not worker.alive(), what="the end of both")

    def test_a_run_can_be_stopped_before_it_has_begun(self):
        self.window.show_source("shared/text.py", 2)
        self.settle()
        self.type("cc__import__('time').sleep(60)<Esc>")
        self.push("Run")
        wait(lambda: self.window.trying.runner.is_running, what="the start")
        worker = self.window.trying.runner.worker
        self.assertTrue(worker.alive())
        self.push("Run")
        self.assertEqual(self.read_label("Result note"), "Stopped.")
        wait(lambda: not worker.alive(), what="the end")


class Leaving(FilesCase):
    def test_changes_are_not_lost_without_a_question(self):
        self.type("Go# more<Esc>")
        self.window.close()
        self.assertTrue(self.window.isVisible())
        self.push("Cancel")
        self.assertTrue(self.window.isVisible())
        self.window.close()
        self.find_widget("Save").click()
        wait(lambda: not self.window.isVisible(), what="closing")
        self.assertTrue(self.read_saved("notes.py").endswith("# more\n"))

    def test_the_window_comes_back_as_it_was(self):
        self.window.open_file("shared/text.py", "tidy")
        self.window.open_file("notes.py", "polish")
        self.window.bench.words.setPlainText("some words")
        self.settle()
        self.window.close()
        place = self.private / "state/gruve-nodes/state.json"
        self.assertEqual(place.stat().st_mode & 0o777, 0o600)
        self.start()
        self.assertEqual((self.wiring.file, self.wiring.name), ("notes.py", "polish"))
        self.assertEqual(self.find_widget("Words to try", QPlainTextEdit).toPlainText(), "some words")

    def test_the_ui_map_says_what_is_on_the_screen(self):
        place = self.private / "map.json"
        self.window.setMinimumSize(0, 0)
        self.window.resize(790, 700)  # The screen of a test ends there.
        map = UiMap(self.window, place, self.window.describe)
        self.canvas.choose(["tidied"])
        self.settle()
        map.write()
        known = json.loads(place.read_text(encoding="utf-8"))
        self.assertEqual((known["file"], known["graph"], known["selection"], known["dirty"], known["problem"]),
                         ("notes.py", "process", ["tidied"], [], None))
        items = {(one["kind"], one["name"]): one for one in known["items"]}
        for thing in (("widget", "Run"), ("widget", "Call line"), ("tree", "shared/text.py"), ("node", "tidied"),
                      ("in", "tidied.text"), ("out", "heard"), ("wire", "heard>tidied.text"), ("library", "ask")):
            self.assertIn(thing, items)
        self.assertEqual(items["widget", "Call line"]["text"], "tidied = tidy(heard)")
        x, y, width, height = items["node", "tidied"]["rect"]
        found = self.canvas.find(self.canvas.mapFromGlobal(QPoint(x + width // 2, y + 8)).toPointF())
        self.assertEqual(found, ("node", "tidied"))
        self.window.filing.rename(Row("file", "notes.py"))
        map.write()
        items = {(one["kind"], one["name"]) for one in json.loads(place.read_text(encoding="utf-8"))["items"]}
        self.assertIn(("widget", "Name"), items)
        self.assertNotIn(("widget", "Run"), items)  # It is covered.
        self.find_widget("Name", QLineEdit)


if __name__ == "__main__":
    unittest.main()
