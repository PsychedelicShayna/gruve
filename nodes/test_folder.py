"""The folder on the disk: its tree, names, moves, trash, and what a call in a file means."""
from pathlib import Path
import unittest

from gruve.nodes.folder import LIBRARY_FILE, Folder, find_examples
from gruve.nodes.testing import FolderCase
from gruve.nodes.writer import CannotEdit


class Case(FolderCase):
    def setUp(self):
        super().setUp()
        self.folder = Folder(self.home)

    def refuse(self, why, action, *arguments):
        with self.assertRaises(CannotEdit) as refusal:
            action(*arguments)
        self.assertIn(why, str(refusal.exception))

    def read(self, path):
        return (self.home / path).read_text(encoding="utf-8")

    def paths(self):
        return [*self.folder.find_files()]


class Tree(Case):
    def test_a_folder_is_a_folder_and_a_file_lists_its_functions(self):
        self.write("notes.py", "def tidy(text): pass\ndef process(heard): pass\n")
        self.write("shared/text.py", "def trim(text): pass\n")
        self.write("prompts/a.md", "x")
        self.write(".trash/old.py", "")
        self.write("__pycache__/x.pyc", "")
        entries = self.folder.scan()
        self.assertEqual([(one.path, one.kind) for one in entries],
                         [("prompts", "folder"), ("shared", "folder"), ("notes.py", "post-processor")])
        self.assertEqual([one.name for one in entries[2].functions], ["tidy", "process"])
        self.assertEqual([(one.path, one.kind) for one in entries[0].items + entries[1].items],
                         [("prompts/a.md", "text"), ("shared/text.py", "python")])

    def test_an_empty_or_missing_folder_is_empty(self):
        self.assertEqual(self.folder.scan(), ())
        self.assertEqual(Folder(self.home / "missing").scan(), ())

    def test_a_draft_counts_and_a_syntax_error_keeps_the_functions(self):
        self.write("notes.py", "def tidy(text): pass\n")
        self.folder.scan()
        self.folder.drafts["notes.py"] = "def tidy(text):\n    return (\n"
        entry = self.folder.scan()[0]
        self.assertEqual([one.name for one in entry.functions], ["tidy"])
        self.assertTrue(entry.problem.startswith("Line 2: "), entry.problem)

    def test_a_file_that_cannot_work_says_why(self):
        self.write("notes.py", "from shared.text import tidy\n@graph\ndef process(heard): return tidy(heard)\n")
        self.write("other.py", "@graph\ndef process(heard):\n    if heard: pass\n")
        self.assertEqual([one.problem for one in self.folder.scan()], [
            "Line 1: there is no shared/text.py, and Python has no module `shared`.",
            "Line 3: `if` is not wiring. Put it in a function, and call that here."])
        self.write("shared/text.py", "def tidy(text): return text\n")
        self.assertEqual(self.folder.describe("notes.py").problem, "")

    def test_a_call_leads_to_the_function_it_means(self):
        self.write("shared/text.py", "def tidy(text): pass\n")
        self.write("shared/more.py", "from .text import tidy\nfrom . import text\n")
        module_text = ("from gruve.nodes import *\nfrom shared.text import tidy as t\nimport shared.text as s\n"
                       "import textwrap, math\nfrom gruve.nodes import ask as query\ndef own(x): pass\n")
        self.write("notes.py", module_text)
        module = self.folder.read_module("notes.py")

        def find(title, path="notes.py", module=module):
            found = self.folder.find(path, module, title)
            return found and (found.path, found.function.name)

        self.assertEqual(find("own"), ("notes.py", "own"))
        self.assertEqual((find("t"), find("s.tidy")), (("shared/text.py", "tidy"),) * 2)
        self.assertEqual((find("paste"), find("query")), ((LIBRARY_FILE, "paste"), (LIBRARY_FILE, "ask")))
        self.assertEqual(find("textwrap.dedent")[1], "dedent")
        self.assertEqual((find("math.floor"), find("str.upper"), find("len")),
                         ((None, "floor"), (None, "str.upper"), (None, "len")))
        self.assertEqual((find("tidy"), find("x.y.z")), (None, None))
        more = self.folder.read_module("shared/more.py")
        self.assertEqual(find("tidy", "shared/more.py", more), ("shared/text.py", "tidy"))
        self.assertEqual(find("text.tidy", "shared/more.py", more), ("shared/text.py", "tidy"))


class Names(Case):
    def test_a_typed_name_becomes_one_that_can_be_imported(self):
        make = self.folder.make_path
        self.assertEqual(make("", "my notes", "post-processor"), "my_notes.py")
        self.assertEqual(make("shared", "text.py", "python"), "shared/text.py")
        self.assertEqual(make("", "work/loud-er", "python"), "work/loud_er.py")
        self.assertEqual(make("prompts", "Tidy it", "text"), "prompts/Tidy it.md")
        self.assertEqual(make("", "2 things", "folder"), "_2_things")

    def test_a_name_that_python_already_uses_is_refused_where_it_matters(self):
        self.refuse("already has a module `email`", self.folder.make_path, "", "email", "python")
        self.refuse("already has a module `numbers`", self.folder.make_path, "", "numbers", "folder")
        self.assertEqual(self.folder.make_path("shared", "email", "python"), "shared/email.py")
        self.refuse("a word of Python", self.folder.make_path, "", "class", "python")
        self.refuse("Give it a name", self.folder.make_path, "", " ", "python")

    def test_nothing_is_overwritten(self):
        self.write("notes.py", "x = 1\n")
        self.refuse("already is a `notes.py`", self.folder.create_post_processor, "notes.py")
        self.write("other.py", "")
        self.refuse("already is a `notes.py`", self.folder.move, "other.py", "notes.py")
        self.assertEqual(self.read("notes.py"), "x = 1\n")
        self.assertEqual(self.folder.make_free_path("", "notes", ".py"), "notes_2.py")


class Changes(Case):
    def test_a_new_post_processor_only_pastes(self):
        self.folder.create_post_processor("notes.py")
        self.assertEqual(self.run_file().pasted, "hello")

    def test_everything_that_names_a_moved_file_follows(self):
        self.write("shared/text.py", "from gruve.nodes import prompt\ndef tidy(text): return text + prompt('p/a.md')\n")
        self.write("p/a.md", "!")
        self.write("notes.py", "from gruve.nodes import *\nfrom shared.text import tidy\n\n"
                               "@graph\ndef process(heard):\n    return paste(tidy(heard))\n")
        self.write("broken.py", "def (\n")
        self.assertEqual(self.run_file().pasted, "hello!")
        self.assertEqual(self.folder.move("shared/text.py", "words.py"), (["notes.py"], ["broken.py"]))
        self.assertIn("from words import tidy", self.read("notes.py"))
        self.assertEqual(self.folder.move("p", "prompts/short")[0], ["words.py"])
        self.assertEqual(self.run_file().pasted, "hello!")
        self.assertEqual(self.paths(), ["broken.py", "notes.py", "words.py", "prompts/short/a.md"])

    def test_a_folder_cannot_go_into_itself(self):
        self.folder.create_folder("shared")
        self.refuse("cannot go into itself", self.folder.move, "shared", "shared/more")

    def test_deleted_things_can_be_restored(self):
        self.write("shared/text.py", "1")
        self.write("shared/more.py", "2")
        self.folder.delete("shared/text.py")
        self.folder.delete("shared")
        self.assertEqual(self.paths(), [])
        self.assertEqual([one.path for one in self.folder.find_deleted()][-1], "shared/text.py")
        for deleted in self.folder.find_deleted():
            self.folder.restore(deleted)
        self.assertEqual((self.read("shared/text.py"), self.read("shared/more.py")), ("1", "2"))
        self.assertEqual(self.folder.find_deleted(), [])
        self.write("a.py", "1")
        deleted = self.folder.delete("a.py")
        self.write("a.py", "2")
        self.assertEqual(self.folder.restore(deleted), "a_2.py")

    def test_a_copy_stands_next_to_its_original(self):
        self.write("work/a.py", "1")
        self.assertEqual(self.folder.duplicate("work/a.py"), "work/a_2.py")
        self.assertEqual(self.folder.duplicate("work/a_2.py"), "work/a_3.py")
        self.assertEqual(self.folder.duplicate("work"), "work_2")
        self.assertEqual(self.read("work_2/a_3.py"), "1")

    def test_uses_name_file_line_and_text(self):
        self.write("a.py", "def tidy(x): return x\ndef more(x): return tidy(x)\n")
        self.write("b.py", "from a import tidy\n\ny = tidy(1)\n")
        self.assertEqual(self.folder.find_uses("a.py", "tidy"), [
            ("a.py", 2, "def more(x): return tidy(x)"), ("b.py", 1, "from a import tidy"), ("b.py", 3, "y = tidy(1)")])
        self.assertEqual(self.folder.find_uses("a.py"), [("b.py", 1, "from a import tidy")])

    def test_saving_follows_a_link_and_keeps_the_mode(self):
        target = self.write("real/notes.py", "1")
        target.chmod(0o640)
        link = self.home / "notes.py"
        link.symlink_to(target)
        self.folder.save("notes.py", "2\r\n")
        self.assertTrue(link.is_symlink())
        self.assertEqual((target.read_bytes(), target.stat().st_mode & 0o777), (b"2\r\n", 0o640))
        self.assertEqual(sorted(path.name for path in Path(self.home / "real").iterdir()), ["notes.py"])


class Examples(FolderCase):
    def test_each_example_does_what_it_says(self):
        folder, pasted, effects = Folder(self.home), {}, {}
        for example in find_examples():
            path = folder.add_example(example)
            self.assertEqual(folder.describe(path).problem, "")
            run = self.run_file(path, words=example.words)
            self.assertNotEqual(run.done["state"], "failed", run.done)
            pasted[example.title] = run.pasted
            effects[example.title] = [(one["name"], one["value"].partition("  ")[2], one["others"])
                                      for one in run.effects if one["name"] != "paste"]
        self.assertEqual(pasted, {
            "Dictate a list": "- Oat milk\n- Two lemons\n- Bread",
            "Names spelled right": "I opened GRUVE in Neovim and looked at the JSON", "Notes to a file": None})
        self.assertCountEqual(effects["Notes to a file"], [("append", "buy oat milk", ["notes.md"]),
                                                           ("notify", "buy oat milk", ["Noted"])])
        self.assertEqual(self.run_file("dictate_a_list.py", "um hello there").pasted, "Hello there")
        self.assertEqual(self.run_file("dictate_a_list.py", "List: milk, next, bread.").pasted, "- Milk\n- Bread")
        self.assertEqual(self.run_file("notes_to_a_file.py", "hello there").pasted, "hello there")
        self.write("names.txt", "neo vim = Neovim\n\nneo")
        self.assertEqual(self.run_file("names_spelled_right.py", "neo vim").pasted, "neo vim")
        (self.home / "names.txt").unlink()
        self.assertEqual(self.run_file("names_spelled_right.py", "neo vim").pasted, "neo vim")

    def test_an_example_replaces_nothing(self):
        self.write("names.txt", "mine")
        folder = Folder(self.home)
        example = next(one for one in find_examples() if one.title == "Names spelled right")
        self.assertEqual([folder.add_example(example), folder.add_example(example)],
                         ["names_spelled_right.py", "names_spelled_right_2.py"])
        self.assertEqual((self.home / "names.txt").read_text(), "mine")


if __name__ == "__main__":
    unittest.main()
