"""A post-processor in GRUVE's hands: put there, dictated through, renamed, and taken out again."""
import asyncio
import json
import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

from gruve.nodes import take
from gruve.nodes.dictation import Dictation, find_models
from gruve.nodes.folder import Folder
from gruve.nodes.testing import FolderCase
from gruve.nodes.writer import CannotEdit
from gruve.service.history import History
from gruve.service.pipeline import Home, deliver

GRUVE = Path(__file__).resolve().parents[1] / "service/bin"
NOTES = """
from gruve.nodes import *
from shared.text import tidy

@graph
def process(heard):
    tidied = tidy(heard)
    append(tidied, "log.md")
    return paste(tidied)
"""
TEXT = """
def tidy(text):
    if "nothing" in text:
        return None
    return text.strip().upper() + open("mark.txt").read()
"""


class DictationCase(FolderCase):
    def setUp(self):
        super().setUp()
        private = tempfile.TemporaryDirectory(prefix="gruve-nodes-")
        self.addCleanup(private.cleanup)
        self.private = Path(private.name).resolve()
        self.presets = self.private / "gruve/presets"
        self.presets.mkdir(parents=True)
        (self.private / "run").mkdir(mode=0o700)
        (self.private / "bin").mkdir()
        self.said = self.private / "said.txt"
        notify = self.private / "bin/notify-send"  # Nothing of a test appears on a real desktop.
        notify.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$@\" > '{self.said}.new'\n"
                          f"mv '{self.said}.new' '{self.said}'\n")
        notify.chmod(0o755)
        change = patch.dict(os.environ, XDG_RUNTIME_DIR=str(self.private / "run"), HOME=str(self.private),
                            XDG_STATE_HOME=str(self.private / "state"), DBUS_SESSION_BUS_ADDRESS="disabled:",
                            PATH=f"{self.private / 'bin'}:{GRUVE}:{os.environ['PATH']}")
        change.start()
        self.addCleanup(change.stop)
        self.write("notes.py", NOTES)
        self.write("shared/text.py", TEXT)
        self.write("mark.txt", "!")
        self.folder = Folder(self.home)
        self.dictation = Dictation(self.folder, self.presets)

    def list_presets(self):
        return {path.relative_to(self.presets).as_posix(): path.read_bytes()
                for path in self.presets.rglob("*") if path.is_file()}


class Dictating(DictationCase):
    def dictate(self, words):
        """What GRUVE pastes, and what it says when something is wrong."""
        pasted = []

        async def send(method, text):
            pasted.append(text)

        async def publish(**status):
            pass
        return pasted, asyncio.run(deliver(Home(self.presets.parent).resolve(), words, publish, send=send))

    def test_the_words_go_through_the_real_file_as_it_is_saved(self):
        link = self.dictation.use("notes.py")
        self.assertEqual(self.dictation.select(link), "")
        self.assertTrue(self.dictation.is_active(link))
        self.assertIn("notes.post.py", Home(self.presets.parent).processor_names())
        self.assertEqual(self.dictate(" hello "), (["HELLO!"], None))
        self.assertEqual((self.home / "log.md").read_text(), "HELLO!\n")
        self.write("shared/text.py", TEXT.replace("upper", "title"))
        self.assertEqual(self.dictate("hello again"), (["Hello Again!"], None))
        self.assertEqual(self.dictate("nothing"), ([], None))

    def test_the_last_dictation_can_be_looked_at(self):
        link = self.dictation.use("notes.py")
        self.dictation.select(link)
        self.assertIsNone(self.dictation.read_last(link))
        (self.home / "mark.txt").unlink()
        self.assertEqual(self.dictate("hello"), ([], "Post-processor failed. No paste was requested from GRUVE."))
        place = take.find_last("notes")
        self.assertEqual((place.stat().st_mode & 0o777, place.parent.stat().st_mode & 0o777), (0o600, 0o700))
        last = self.dictation.read_last(link)
        self.assertEqual(last["words"], "hello")
        done = last["events"][-1]
        self.assertEqual((done["state"], done["file"], done["line"], done["node"]),
                         ("failed", "shared/text.py", self.line_of("open(", "shared/text.py"), "tidied"))
        self.assertEqual(last["texts"]["shared/text.py"], (self.home / "shared/text.py").read_text())
        History(self.private / "state/gruve/dictation/selection.json").set_enabled(Home(self.presets.parent), False)
        self.dictate("hello")
        self.assertIsNone(self.dictation.read_last(link))

    def test_what_is_pasted_is_not_lost_when_something_else_fails(self):
        self.write("notes.py", NOTES.replace('append(tidied, "log.md")', "tidied.stripe()"))
        self.dictation.select(self.dictation.use("notes.py"))
        self.assertEqual(self.dictate("hello"), (["HELLO!"], None))
        done = json.loads(take.find_last("notes").read_text())["events"][-1]
        self.assertEqual((done["state"], done["paste"]), ("failed", "HELLO!"))
        end = time.monotonic() + 5
        while not self.said.exists() and time.monotonic() < end:  # Nobody waits for it, least of all the words.
            time.sleep(.01)
        self.assertEqual(self.said.read_text().splitlines()[-2:], [
            "The post-processor failed",
            f"notes.py, line {self.line_of('tidied.stripe()')}. Choose Last dictation in gruve-nodes to see why."])


class Files(DictationCase):
    def test_stopping_takes_back_exactly_what_was_written(self):
        (self.presets / "grammar").mkdir()
        (self.presets / "grammar/10-fix.py").write_text("pass\n")
        before = self.list_presets()
        self.dictation.use("notes.py")
        self.assertGreater(len(self.list_presets()), len(before) + 5)
        self.assertEqual(self.dictation.remove(self.dictation.find_links()["notes.py"]), [])
        self.assertEqual(self.list_presets(), before)
        self.assertEqual([path.name for path in self.presets.iterdir()], ["grammar"])
        self.assertEqual(self.dictation.find_links(), {})

    def test_what_somebody_else_wrote_is_never_touched(self):
        for name in ("notes", "notes.post.py"):
            with self.subTest(name):
                place = self.presets / name
                place.mkdir() if name == "notes" else place.write_text("mine")
                with self.assertRaisesRegex(CannotEdit, "already has a `notes`, which was not made here"):
                    self.dictation.use("notes.py")
                self.assertEqual([path.name for path in self.presets.iterdir()], [name])
                place.rmdir() if name == "notes" else place.unlink()
        link = self.dictation.use("notes.py", "my-notes")
        self.assertTrue((self.presets / "my-notes.post.py").is_file())
        changed = self.presets / "my-notes/run.py"
        changed.write_text("mine")
        self.dictation.refresh()
        self.assertEqual(changed.read_text(), "mine")
        self.assertEqual(self.dictation.remove(link), ["my-notes/run.py"])
        self.assertEqual(self.list_presets(), {"my-notes/run.py": b"mine"})

    def test_a_file_that_moves_is_still_the_one_that_is_dictated_through(self):
        self.dictation.use("notes.py")
        self.dictation.follow_moves({"notes.py": "daily/ideas.py"}.get)
        self.assertEqual([*self.dictation.find_links()], ["daily/ideas.py"])
        self.assertIn("'file': 'daily/ideas.py'", (self.presets / "notes/run.py").read_text())
        self.assertEqual(self.dictation.remove(self.dictation.find_links()["daily/ideas.py"]), [])

    def test_an_older_runner_is_replaced(self):
        self.dictation.use("notes.py")
        now = self.list_presets()
        texts = Dictation.make_texts
        with patch.object(Dictation, "make_texts", lambda self, link: {
                "notes/nodes/older.py": "# Gone since.\n",
                **{path: text + "# Older.\n" for path, text in texts(self, link).items()}}):
            self.dictation.refresh()
        self.assertIn("notes/nodes/older.py", self.list_presets())
        self.dictation.refresh()
        self.assertEqual({path: text for path, text in self.list_presets().items() if path != "notes/gruve-nodes.json"},
                         {path: text for path, text in now.items() if path != "notes/gruve-nodes.json"})

    def test_gruve_goes_back_to_what_it_used_before(self):
        self.dictation.use("notes.py")
        self.write("other.py", NOTES)
        first = self.dictation.find_links()["notes.py"]
        self.assertEqual(self.dictation.let_go(first), ("", ""))  # It was never chosen.
        self.dictation.select(first)
        second = self.dictation.use("other.py")
        self.dictation.select(second)
        self.assertEqual(self.dictation.let_go(second), ("notes.post.py", ""))
        self.assertTrue(self.dictation.is_active(first))
        self.assertEqual(self.dictation.let_go(first), ("", ""))
        self.assertEqual(self.dictation.find_active(), "")

    def test_without_gruve_there_is_a_reason(self):
        link = self.dictation.use("notes.py")
        with patch.dict(os.environ, PATH="/usr/bin"):
            self.assertEqual(self.dictation.select(link), "it is not installed here")
        (self.presets / "notes.post.py").unlink()
        self.assertIn("notes.post.py is not a directory or executable", self.dictation.select(link))

    def test_gruve_can_say_who_gets_the_words(self):
        self.write("notes.py", "from gruve.nodes import *\nfrom shared import text\nimport shared.more\n"
                               "def process(heard):\n    return text.tidy(heard)\n")
        self.write("shared/text.py", "from .slow import *\nMINE = Model('openai', 'some')\n"
                                     "def tidy(text):\n    return ask(text, 'x', MINE)\n")
        self.write("shared/slow.py", "from gruve.nodes import *\ndef check(text):\n    return score(text, a='b')\n")
        self.write("shared/more.py", "from gruve.nodes import ask\ndef more(text):\n    return ask(text, 'y')\n")
        self.write("other.py", "from gruve.nodes import LUNA\n")
        self.assertEqual(find_models(self.folder, "notes.py"), ["HAIKU", "JEV", "LUNA"])
        self.dictation.select(self.dictation.use("notes.py"))
        info = Home(self.presets.parent).resolve().step_info[0]
        self.assertEqual(sorted(info["providers"]), ["Anthropic", "OpenAI", "OpenRouter"])


if __name__ == "__main__":
    unittest.main()
