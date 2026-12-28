"""Imports and paths follow when files move and functions are renamed."""
import unittest

from gruve.nodes import links, reader


def follow(text, moves, path="notes.py"):
    return links.apply(text, links.follow_moves(reader.read(text), path, moves))


def rename(text, path, home, old, new):
    return links.apply(text, links.rename_function(reader.read(text), path, home, old, new))


class Moves(unittest.TestCase):
    def test_every_way_to_import_a_file_follows(self):
        moves = {"shared/text.py": "words.py"}
        for before, after in {
            "from shared.text import tidy  # keep": "from words import tidy  # keep",
            "from shared.text import (\n    tidy,\n    trim as cut,\n)":
                "from words import (\n    tidy,\n    trim as cut,\n)",
            "import shared.text\nx = shared.text.tidy": "import words\nx = words.tidy",
            "import shared.text as t\nx = t.tidy": "import words as t\nx = t.tidy",
            "from shared import text, other": "from shared import other\nimport words as text",
            "def f():\n    from shared.text import tidy": "def f():\n    from words import tidy",
            "from shared.texts import tidy": "from shared.texts import tidy",
        }.items():
            with self.subTest(before):
                self.assertEqual(follow(before, moves), after)

    def test_a_file_that_only_gets_another_name_keeps_the_local_one(self):
        self.assertEqual(follow("from shared import text", {"shared/text.py": "shared/words.py"}),
                         "from shared import words as text")
        self.assertEqual(follow("from shared import text as t", {"shared/text.py": "shared/words.py"}),
                         "from shared import words as t")

    def test_a_folder_takes_everything_in_it_along(self):
        text = "from shared.text import tidy\n" \
               "from shared import other\nimport shared.more.deep\nx = shared.more.deep.y\n"
        self.assertEqual(follow(text, {"shared": "common"}), text.replace("shared", "common"))

    def test_relative_imports_are_written_out_when_their_file_moves(self):
        text = "from .text import tidy\nfrom . import other\n"
        self.assertEqual(follow(text, {"shared/words.py": "words.py"}, "shared/words.py"),
                         "from shared.text import tidy\nfrom shared import other\n")
        self.assertEqual(follow("from .text import tidy", {"shared/text.py": "shared/words.py"}, "shared/other.py"),
                         "from shared.words import tidy")
        self.assertEqual(follow("from .text import tidy", {"notes.py": "note.py"}, "shared/other.py"),
                         "from .text import tidy")

    def test_a_local_name_is_not_mistaken_for_the_file(self):
        text = "import text\nx = text.tidy\ndef f(text):\n    return text.strip()\ny = [text for text in 'ab']\n"
        self.assertEqual(follow(text, {"text.py": "words.py"}), text.replace("import text", "import words")
                         .replace("x = text", "x = words"))

    def test_the_paths_of_prompts_and_notes_follow(self):
        text = ('a = prompt("prompts/tidy.md")\nappend(a, "prompts/tidy.md")\nappend(a, path="log.md")\n'
                'b = "prompts/tidy.md"\n')
        self.assertEqual(follow(text, {"prompts": "rules", "log.md": "logs/a.md"}),
                         'a = prompt("rules/tidy.md")\nappend(a, "rules/tidy.md")\nappend(a, path="logs/a.md")\n'
                         'b = "prompts/tidy.md"\n')


class Functions(unittest.TestCase):
    def test_a_function_is_renamed_where_it_is_defined_and_used(self):
        text = ("@mark\ndef tidy(text): return tidy(text)\n\ndef other(tidy): return tidy\n\n"
                "class A:\n    def tidy(self): return tidy(1)\n")
        self.assertEqual(rename(text, "a.py", "a.py", "tidy", "neat"),
                         "@mark\ndef neat(text): return neat(text)\n\ndef other(tidy): return tidy\n\n"
                         "class A:\n    def tidy(self): return neat(1)\n")

    def test_other_files_follow_in_their_own_way(self):
        for before, after in {
            "from a.b import tidy\nx = tidy('ü') + tidy(1)": "from a.b import neat\nx = neat('ü') + neat(1)",
            "from a.b import tidy as t\nx = t(1)": "from a.b import neat as t\nx = t(1)",
            "from a.b import tidy\nneat = 1\nx = tidy(1)": "from a.b import neat as tidy\nneat = 1\nx = tidy(1)",
            "import a.b\nx = a.b.tidy(1)": "import a.b\nx = a.b.neat(1)",
            "from a import b\nx = b.tidy(1)": "from a import b\nx = b.neat(1)",
            "from .b import tidy\nx = tidy(1)": "from .b import neat\nx = neat(1)",
            "from b import tidy\nx = tidy(1)": "from b import tidy\nx = tidy(1)",
        }.items():
            with self.subTest(before):
                self.assertEqual(rename(before, "a/c.py", "a/b.py", "tidy", "neat"), after)

    def test_uses_are_named_by_line(self):
        module = reader.read("from a import tidy, trim\n\nx = tidy(1)\ny = trim(x)\n")
        self.assertEqual(links.find_uses(module, "b.py", "a.py"), [1])
        self.assertEqual(links.find_uses(module, "b.py", "a.py", "tidy"), [1, 3])
        self.assertEqual(links.find_uses(module, "b.py", "c.py"), [])
        self.assertEqual(links.find_uses(reader.read("def a(): pass\na()\n"), "a.py", "a.py", "a"), [2])


if __name__ == "__main__":
    unittest.main()
