"""A folder of post-processors for a test, what became of a run in it, and a GRUVE that dictates through it."""
import asyncio
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest.mock import patch

from gruve.core import process  # noqa: F401  It takes what is installed out of PATH, before a test adds to it.

GRUVE = Path(__file__).resolve().parents[1] / "service/bin"  # The command of this source tree.
HEAD = "from gruve.nodes import *\nimport time\n\n"

# What the graphs of the tests are made of.
FUNCTIONS = """
def shout(text, times=1):
    return text.upper() + "!" * times

def nothing(text):
    return None

def fail(text):
    raise ValueError(f"no {text}")

def slow(text, seconds=5):
    time.sleep(seconds)
    return f"{text} after {seconds}"

def join(*parts, by="-"):
    return by.join(parts)
"""


class Result:
    """The events of one run, by node."""

    def __init__(self, events):
        self.events = events
        self.done = events[-1]
        self.nodes = {event["node"]: event for event in events if event["event"] == "node"}
        self.effects = [event for event in events if event["event"] == "effect"]
        self.printed = [event["text"] for event in events if event["event"] == "print"]

    @property
    def pasted(self):
        return self.done["paste"]

    def state(self, node):
        return self.nodes[node]["state"]

    def why(self, node):
        return self.nodes[node]["why"]

    def value(self, node):
        return self.nodes[node]["value"]


class FolderCase(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="gruve-nodes-")
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name).resolve()

    def write(self, path, text):
        path = self.home / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(textwrap.dedent(text), encoding="utf-8")
        return path

    def line_of(self, words, file="notes.py"):
        """The line, from 1, that these words are on."""
        text = (self.home / file).read_text(encoding="utf-8")
        return text[:text.index(words)].count("\n") + 1

    def run_file(self, file="notes.py", words="hello", *, errors="", **request):
        """What a worker says about a run, as the editor and the command get to hear it."""
        request = {"home": str(self.home), "file": file, "words": words, **request}
        done = subprocess.run([sys.executable, "-m", "gruve.nodes.worker"], input=json.dumps(request), text=True,
                              capture_output=True, timeout=30, env={**os.environ, "PYTHONDONTWRITEBYTECODE": "1"})
        self.assertEqual((done.returncode, done.stderr), (0, errors))
        return Result([json.loads(line) for line in done.stdout.splitlines()])

    def run_graph(self, body, more="", words="hello", **request):
        """Run a `process(heard)` with these lines, next to FUNCTIONS and more of them."""
        body = textwrap.indent(textwrap.dedent(body).strip("\n"), "    ")
        self.write("notes.py", f"{HEAD}{FUNCTIONS}\n{textwrap.dedent(more)}\n\n@graph\ndef process(heard):\n{body}\n")
        return self.run_file(words=words, **request)


class DictationCase(FolderCase):
    """With settings of GRUVE that are only for this test."""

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

    def list_presets(self):
        return {path.relative_to(self.presets).as_posix(): path.read_bytes()
                for path in self.presets.rglob("*") if path.is_file()}

    def dictate(self, words):
        """What GRUVE pastes, and what it says when something is wrong."""
        from gruve.service.pipeline import Home, deliver
        pasted = []

        async def send(method, text):
            pasted.append(text)

        async def publish(**status):
            pass
        return pasted, asyncio.run(deliver(Home(self.presets.parent).resolve(), words, publish, send=send))
