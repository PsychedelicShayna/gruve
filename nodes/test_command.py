"""`gruve-nodes run`, as somebody at a terminal uses it."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from gruve.nodes.testing import FolderCase

COMMAND = Path(__file__).with_name("gruve-nodes")
NOTES = """
from gruve.nodes import *

def fail(text):
    raise ValueError("not now")

@graph
def process(heard):
    loud = heard.upper()
    append(loud, "log.md")
    paste(loud)

@graph
def broken(heard):
    paste(fail(heard))

def quiet(heard):
    print("thinking")
"""


class Command(FolderCase):
    def command(self, *arguments, words="hello\n", cwd=None):
        done = subprocess.run([COMMAND, "run", *arguments], input=words, text=True, capture_output=True, timeout=30,
                              cwd=cwd or self.home)
        return done.returncode, done.stdout, done.stderr

    def setUp(self):
        super().setUp()
        self.write("notes.py", NOTES)

    def test_the_paste_is_the_output_and_other_effects_are_only_named(self):
        self.assertEqual(self.command("notes.py"), (0, "HELLO\n", "would append: HELLO, log.md\n"))
        self.assertFalse((self.home / "log.md").exists())
        self.assertEqual(self.command("notes.py", "--real"), (0, "HELLO\n", "append: HELLO, log.md\n"))
        self.assertEqual((self.home / "log.md").read_text(), "HELLO\n")

    def test_a_failure_names_its_file_and_line(self):
        self.assertEqual(self.command("notes.py", "--function", "broken"), (1, "", "notes.py:5: ValueError: not now\n"))

    def test_nothing_to_paste_is_no_failure(self):
        self.assertEqual(self.command("notes.py", "--function", "quiet"), (0, "", "thinking\nNothing to paste.\n"))

    def test_a_trace_says_what_became_of_every_wire(self):
        self.write("ways.py", """\
from gruve.nodes import *

def sort(text): return text, None
def fail(text): raise ValueError("no")

@graph
def process(heard):
    a, b = sort(heard)
    copy(fail(a))
    return paste(b or a)
""")
        status, pasted, said = self.command("ways.py", "--trace")
        self.assertEqual((status, pasted), (1, "hello\n"))
        self.assertCountEqual([line.partition(" ms  ")[2] for line in said.splitlines() if " ms  " in line], [
            "heard = 'hello'", "a = 'hello'", "b = nothing", "fail = failed: ValueError: no (ways.py:4)",
            "copy = did not run: `fail` failed", "or = 'hello'", "paste = 'hello'", "return = 'hello'"])

    def test_a_file_can_be_named_from_its_folder(self):
        self.assertEqual(self.command("notes.py", "--home", self.home, cwd="/")[:2], (0, "HELLO\n"))
        status, _, said = self.command("other.py", "--home", self.home)
        self.assertEqual((status, said), (1, f"There is no other.py here or in {self.home}.\n"))


class Launcher(unittest.TestCase):
    def test_a_shell_can_start_it_too(self):
        # A shell that reads Python takes `import` for a program, and that holds the mouse until somebody clicks.
        folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (folder / "import").write_text(f"#!/bin/sh\necho started >> '{folder}/marker'\n")
        (folder / "import").chmod(0o755)
        shown = dict(env={**os.environ, "PATH": f"{folder}:{os.environ['PATH']}", "DISPLAY": ""}, text=True,
                     capture_output=True, timeout=30)
        subprocess.run(["sh", "-c", "import sys"], **shown)
        (folder / "marker").unlink()  # So we would notice.
        for shell in [], ["sh"], ["bash"]:
            with self.subTest(shell):
                done = subprocess.run([*shell, COMMAND, "--help"], **shown)
                self.assertFalse((folder / "marker").exists())
                self.assertEqual((done.returncode, done.stdout[:18]), (0, "usage: gruve-nodes"), done.stderr)


if __name__ == "__main__":
    unittest.main()
