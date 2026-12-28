"""How a run finds the files of a folder, and text that is not saved yet."""
import unittest

from gruve.nodes.testing import FolderCase


class Files(FolderCase):
    def test_imports_start_at_the_folder_and_nothing_is_written_there(self):
        self.write("shared/text.py", "from .more import end\ndef tidy(text): return text.strip() + end\n")
        self.write("shared/more.py", "end = '.'\n")
        self.write("prompts/end.md", "from a prompt")
        run = self.run_graph('a = tidy(heard)\nb = prompt("prompts/end.md")\nreturn paste([a, b])',
                             "from shared.text import tidy")
        self.assertEqual(run.pasted, "hello.\nfrom a prompt")
        self.assertEqual(sorted(path.name for path in self.home.rglob("*") if path.is_file()),
                         ["end.md", "more.py", "notes.py", "text.py"])

    def test_a_plain_path_means_the_folder_wherever_the_run_was_started(self):
        self.write("names.txt", "Ada")
        self.write("notes.py", "from gruve.nodes import *\n"
                               "def process(heard): return paste(open('names.txt').read())\n")
        self.assertEqual(self.run_file().pasted, "Ada")

    def test_text_that_is_not_saved_runs_instead_of_the_file(self):
        self.write("shared/text.py", "def tidy(text): return 'old'\n")
        self.write("notes.py", "from gruve.nodes import *\nfrom shared.text import tidy\nfrom fresh import dot\n"
                               "def process(heard): return paste(tidy(heard) + dot + prompt('p.md'))\n")
        run = self.run_file(drafts={"shared/text.py": "def tidy(text): return 'new'\n", "fresh.py": "dot = '.'\n",
                                    "p.md": "draft"})
        self.assertEqual(run.pasted, "new.draft")

    def test_a_file_named_like_a_module_of_python_does_not_replace_it(self):
        self.write("email.py", "from gruve.nodes import *\nimport http.client\n"
                               "def process(heard): return paste(heard + http.client.__name__)\n")
        self.assertEqual(self.run_file("email.py").pasted, "hellohttp.client")

    def test_a_file_that_does_not_load_names_its_line(self):
        self.write("notes.py", "x = 1\nraise RuntimeError('not today')\n")
        done = self.run_file().done
        self.assertEqual((done["state"], done["why"], done["line"]), ("failed", "RuntimeError: not today", 2))
        self.write("notes.py", "def process(heard):\n    return (\n")
        done = self.run_file().done
        self.assertEqual((done["state"], done["file"], done["line"]), ("failed", "notes.py", 2))
        self.write("notes.py", "x = 1\n")
        self.assertIn("no function `process`", self.run_file().done["why"])

    def test_what_a_program_prints_does_not_disturb_the_events(self):
        self.write("notes.py", "import os\nfrom gruve.nodes import *\ndef process(heard):\n"
                               "    os.system('echo from a program')\n    print('a', end='')\n    print('b')\n"
                               "    return paste(heard)\n")
        run = self.run_file(errors="from a program\n")
        self.assertEqual((run.pasted, run.printed), ("hello", ["ab"]))


if __name__ == "__main__":
    unittest.main()
