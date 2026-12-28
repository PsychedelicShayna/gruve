"""A folder of post-processors for a test, and what became of a run in it."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest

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
