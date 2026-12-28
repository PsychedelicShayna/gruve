"""What the quick add offers for the text that somebody typed, and the code that comes of it."""
import unittest

from gruve.nodes.editor.choices import list_choices, make_choice, prepare, search
from gruve.nodes.folder import LIBRARY_FILE, Folder
from gruve.nodes.testing import FolderCase
from gruve.nodes.writer import Sketch

NOTES = """\
from gruve.nodes import *


def shout(text):
    return text.upper()


@graph
def process(heard):
    loud = shout(heard)
    return paste(loud)
"""


class Choices(FolderCase):
    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)
        self.write("shared/text.py", 'def tidy(text):\n    """Take extra spaces out."""\n    return text\n')
        self.write("letter.py", NOTES)
        self.write("prompts/short.md", "Make it short.")
        self.folder = Folder(self.home)
        self.choices = list_choices(self.folder, "notes.py", "process")

    def offer(self, typed, wire=""):
        module = self.folder.read_module("notes.py")
        return [(choice.kind, choice.title) for choice in
                search(self.choices, typed, module, module.graphs["process"], wire)]

    def add(self, choice):
        """The lines that are new after adding this one."""
        module = self.folder.read_module("notes.py")

        def find(module, title):
            found = self.folder.find("notes.py", module, title)
            return found and found.function
        sketch = Sketch(module.text, "process", find)
        code, function = prepare(sketch, choice, "notes.py")
        sketch.add(code, function=function, source="loud")
        before = NOTES.splitlines()
        return [line.strip() for line in sketch.finish().splitlines() if line.strip() and line not in before]

    def test_this_file_comes_first_and_the_library_last(self):
        found = [(choice.title, choice.note) for choice in self.choices]
        self.assertEqual(found[:5], [("shout", "this file"), ("shout", "letter.py"), ("letter", "letter.py"),
                                     ("tidy", "shared/text.py"), ("prompts/short.md", "instructions")])
        self.assertEqual({note for _, note in found[5:]}, {"library"})
        self.assertNotIn("graph", [title for title, _ in found])

    def test_a_name_finds_what_it_begins_before_what_only_talks_about_it(self):
        self.assertEqual(self.offer("ti")[0], ("function", "tidy"))
        self.assertEqual(self.offer("extra spaces"), [("function", "tidy")])
        self.assertEqual(self.offer("clip")[:2], [("new", "Create function clip"), ("effect", "copy")])

    def test_an_unknown_name_can_become_a_function(self):
        self.assertEqual(self.offer("soften"), [("new", "Create function soften")])
        for taken in ("loud", "sorted", "if", "two words"):
            self.assertNotIn("new", [kind for kind, _ in self.offer(taken)], taken)

    def test_python_itself_can_be_used(self):
        self.assertEqual(self.offer("textwrap.dedent"), [("python", "textwrap.dedent")])
        self.assertEqual(self.offer("heard + loud"), [("expression", "heard + loud")])
        self.assertEqual(self.offer(".strip()", "heard"), [("expression", "heard.strip()")])
        self.assertEqual(self.offer("heard.strip("), [])

    def test_whatever_is_chosen_becomes_a_line_that_runs(self):
        by_title = {(choice.title, choice.note): choice for choice in self.choices}
        module = self.folder.read_module("notes.py")
        typed = {title: choice for text in ("textwrap.dedent", "sorted", "soften", "loud.strip()")
                 for choice in search([], text, module, module.graphs["process"]) for title in [choice.name]}
        for choice, lines in (
                (by_title["tidy", "shared/text.py"], ["from shared.text import tidy", "tidy_out = tidy(loud)"]),
                (by_title["letter", "letter.py"],
                 ["from letter import process as letter", "letter_out = letter(loud)"]),
                (by_title["prompts/short.md", "instructions"], ['instructions = prompt("prompts/short.md")']),
                (by_title["each", "library"], ["results = each(function=str.strip, items=loud)"]),
                (typed["textwrap.dedent"], ["from textwrap import dedent", "dedent_out = dedent(loud)"]),
                (typed["sorted"], ["sorted_out = sorted(loud)"]),
                (typed["soften"], ["def soften(text):", "return text", "soften_out = soften(loud)"]),
                (typed["loud.strip()"], ["strip_out = loud.strip()"])):
            with self.subTest(choice.title):
                self.assertEqual(self.add(choice), lines)

    def test_what_is_dragged_from_a_list_is_the_same_choice(self):
        for path, name in (("notes.py", "shout"), ("shared/text.py", "tidy"), (str(LIBRARY_FILE), "ask")):
            choice = make_choice(self.folder, path, name, "notes.py")
            self.assertEqual((choice.kind, choice.name), ("function", name))
        self.assertEqual(self.add(make_choice(self.folder, "prompts/short.md", "prompt", "notes.py")),
                         ['instructions = prompt("prompts/short.md")'])


if __name__ == "__main__":
    unittest.main()
