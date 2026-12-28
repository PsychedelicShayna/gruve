"""What is not there is said before anything runs, and a run fails at the same place."""
import unittest

from gruve.nodes.check import Check
from gruve.nodes.folder import Folder
from gruve.nodes.testing import FolderCase

FILES = {
    "shared/text.py": "from gruve.nodes import *\ndef tidy(text): return text.strip()\nLIMIT = 3\n",
    "shared/broken.py": "def tidy(text):\n    return (\n",
    "shared/needy.py": "from shared import gone\n",
    "pack/__init__.py": "from .inner import tidy\n",
    "pack/inner.py": "from . import other\ndef tidy(text): return text\n",
    "pack/other.py": "import pack.inner\n",
    "both.py": "",
    "both/inner.py": "",
    "star.py": "from shared.text import *\n",
    "late.py": "def __getattr__(name): return str.strip\n",
}


class Case(FolderCase):
    def setUp(self):
        super().setUp()
        self.folder = Folder(self.home)
        for path, text in FILES.items():
            self.write(path, text)

    def write_graph(self, *lines, before=""):
        body = "".join(f"    {line}\n" for line in lines)
        self.write("notes.py", f"from gruve.nodes import *\n{before}\n\n@graph\ndef process(heard):\n{body}")

    def find_problem(self):
        problem = Check(self.folder).find_problem("notes.py")
        return problem.tell("notes.py") if problem else ""

    def find_gaps(self):
        module = self.folder.read_module("notes.py")
        return Check(self.folder).find_gaps("notes.py", module, module.graphs["process"])


class Imports(Case):
    def test_an_import_that_leads_nowhere_says_so_and_fails(self):
        for line, expected in {
            "from shared.words import tidy": "Line 2: there is no shared/words.py.",
            "from shared import words": "Line 2: there is no shared/words.py.",
            "import words": "Line 2: there is no words.py, and Python has no module `words`.",
            "from words.more import *": "Line 2: there is no words/more.py, and Python has no module `words`.",
            "from shared.text import clean": "Line 2: shared/text.py has no `clean`.",
            "import shared.text.tidy": "Line 2: there is no shared/text/tidy.py.",
            "from both import inner": "Line 2: both.py hides the folder both.",
            "from .shared.text import tidy": "Line 2: write `from shared.text import tidy`, without dots in front.",
            "from . import star": "Line 2: write `import star`, without dots in front.",
            "from gruve.nodes import past": "Line 2: the library has no `past`.",
            "from shared.broken import tidy": "shared/broken.py, line 2: '(' was never closed.",
            "from shared.needy import tidy": "shared/needy.py, line 1: there is no shared/gone.py.",
        }.items():
            with self.subTest(line):
                self.write_graph("return paste(heard)", before=line)
                problem = Check(self.folder).find_stop("notes.py")
                self.assertEqual((problem.tell("notes.py"), self.find_problem()), (expected, expected))
                done = self.run_file().done
                self.assertEqual((done["state"], done["file"], done["line"]), ("failed", problem.file, problem.line))

    def test_what_works_or_may_work_is_left_alone(self):
        self.write_graph("return paste(heard)", before="""\
import textwrap, os.path, shared.text, pack.inner, shared.text as s
from os import path
from shared import text
from shared.text import tidy, LIMIT, paste as other, __doc__ as doc
from pack import tidy as t, inner, other as o
from star import tidy as u
from late import anything
from gruve.nodes import engine, ask as query
from gruve.nodes.library import score
try:
    import words
except ImportError:
    words = None
if not words:
    def later():
        from words import gone
""")
        self.assertEqual(self.find_problem(), "")
        self.assertEqual(self.run_file().pasted, "hello")

    def test_a_text_that_is_not_saved_counts(self):
        self.write_graph("return paste(heard)", before="from shared.fresh import tidy")
        self.folder.drafts["shared/fresh.py"] = "def tidy(text): return text\n"
        self.assertEqual(self.find_problem(), "")
        self.folder.drafts["shared/fresh.py"] = "def tidy(text): return (\n"
        self.assertIn("shared/fresh.py, line 1", self.find_problem())


class Graphs(Case):
    def test_each_node_says_what_it_needs_and_does_not_find(self):
        self.write_graph(
            "a = loud(heard)", "b = own(heard, WORDS)", "c = text.tidy(a)", "d = text.clean(b)", "e = s.clean(c)",
            "f = each(text.clean, [d, e])", 'g = f"{f}, {LOST}"', 'h = own(g, prompt("gone.md"))',
            'i = prompt("gone.md")', 'j = own(prompt("shared/text.py"), LIMIT)', "k = own(i, how=lost)",
            "return paste(k)",
            before="from shared.words import loud, WORDS\nfrom shared.text import LIMIT\nfrom shared import text\n"
                   "import shared.text as s\ndef own(text, how=None): return text\n")
        file, clean, prompt = "there is no shared/words.py.", "shared/text.py has no `clean`.", "there is no gone.md."
        self.assertEqual(self.find_gaps(), {"a": file, "b": file, "d": clean, "e": clean, "f": clean,
                                            "g": "nothing here is called `LOST`.", "h": prompt, "i": prompt})

    def test_a_wire_and_a_function_of_ones_own_are_not_what_was_imported(self):
        self.write_graph("loud = own(heard)", 'return paste(f"{loud}{prompt(loud)}")',
                         before="from shared.words import loud\ndef own(text): return text\n"
                                "def prompt(text): return text\n")
        self.assertEqual(self.find_gaps(), {})
        self.write_graph('return paste(prompt("gone.md"))', before="def prompt(text): return text\n")
        self.assertEqual(self.find_gaps(), {})
        self.assertEqual(self.run_file().pasted, "gone.md")

    def test_a_file_names_the_first_thing_that_cannot_work_in_any_of_its_graphs(self):
        for lines, expected in (
            (["return paste(heard)"], ""),
            (["for a in heard:", "    a"], "Line 6: `for` is not wiring. Put it in a function, and call that here."),
            (["a = loud(heard)", 'return paste(prompt("gone.md"))'], "Line 6: nothing here is called `loud`."),
            (["return paste(gone)", 'paste(heard)'], "Line 7: nothing after the return would run."),
            (["paste(heard)", "return paste(gone)"], "Line 7: nothing here is called `gone`."),
        ):
            with self.subTest(lines):
                self.write_graph(*lines)
                self.assertEqual(self.find_problem(), expected)


if __name__ == "__main__":
    unittest.main()
