"""A Python post-processor drawn as nodes: the same request and the same paste, or no drawing at all."""
import asyncio
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ..post import migrate
from ..post.stand_in import StandIn
from ..post.worker import evaluate
from ..service.pipeline import Home
from . import compiler, redraw, store

COCONUT = unittest.skipIf(compiler.interpreter() is None, "Coconut is not installed")
GRAPH = """#!/usr/bin/env python3
from gruve.post import graph, node, paste, run, source

said = source()
step = node('clean.py', said)
deliver = paste(step)
process = graph()

if __name__ == "__main__":
    run(process)
"""
SHORT = migrate._SCRIPT.format(head='"""Clean up."""\n', names="Conversation, Effort, Thinking, Tier, endpoints, prompt, run", definitions="",
                               system='prompt("rules.md")', endpoint="endpoints.ANTHROPIC_MESSAGES",
                               arguments='model="claude-haiku-5-5", effort=Effort.LOW, thinking=Thinking.DISABLED')
LONG = '''"""Clean up."""
from gruve.post import Conversation, Effort, Tier, Transcript, endpoints, prompt
from gruve.shape.filters.prelude import unwrap_transcript


async def process(value: Transcript) -> Transcript:
    instructions = prompt('rules.md')
    words = (value.text or "").strip()
    if not words or not instructions.strip():
        raise ValueError("Check the transcript.")

    transcript = f"<transcript>\\n{words}\\n</transcript>"
    chat = Conversation(system=instructions)
    chat.append_user(transcript)
    reply = (await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW, tier=Tier.PRIORITY)).text
    cleaned = unwrap_transcript(reply)
    if not cleaned or "\\x00" in cleaned:
        raise ValueError("Empty.")
    return value.with_text(cleaned)
'''


class RedrawTests(unittest.TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.home.ensure()

    def write(self, name, node, graph=GRAPH):
        folder = self.home.presets / name
        folder.mkdir()
        for file, text in (("main.graph.py", graph), ("clean.py", node), ("rules.md", "Tidy up.")):
            (folder / file).write_text(text)
        return folder

    def sent(self, folder, answer):
        data = dict(text="  hello \n", draft=None, revision=None, trace=False)
        with StandIn(answer=answer) as provider:
            pastes = asyncio.run(evaluate(self.home.presets, folder / "main.graph.py", data))["pastes"]
        return [(request.url, request.headers, request.body) for request in provider.requests], pastes

    @COCONUT
    def test_the_drawing_sends_and_pastes_what_the_python_did(self):
        folders = [self.write("short", SHORT), self.write("long", LONG)]
        answers = ("<transcript>\nHello, <transcript> is a tag.\n</transcript>", " Hello. ")
        before = [[self.sent(folder, answer) for answer in answers] for folder in folders]
        kept = redraw.apply(self.home, redraw.review(self.home))
        self.assertEqual([[self.sent(folder, answer) for answer in answers] for folder in folders], before)
        self.assertEqual(before[0][0][1][0]["text"], "Hello, <transcript> is a tag.")
        for folder, source in zip(folders, (SHORT, LONG)):
            doc = store.open_graph(folder / store.ENTRY)
            self.assertEqual(store.problems(doc), {})
            self.assertEqual([box.type for box in doc.graph.boxes if box.type in ("ask", "endpoint", "load_file")], ["endpoint", "load_file", "ask"])
            self.assertEqual((kept / folder.name / "clean.py").read_text(), source)
            self.assertEqual((kept / folder.name / "main.graph.py").read_text(), GRAPH)
            self.assertEqual(sorted(p.name for p in folder.iterdir() if not p.name.startswith((".", "__"))),
                             ["main.graph.coco", "main.graph.py", "rules.md"])
        self.assertEqual(redraw.review(self.home), [])

    def test_anything_that_is_not_exactly_this_stays_python(self):
        for name, node, graph in (
                ("step", SHORT.replace("{said.strip()}", "{said.strip().lower()}"), GRAPH),
                ("answer", SHORT.replace("return reply.text", "print(reply)\n    return reply.text"), GRAPH),
                ("helper", "import os\n" + LONG, GRAPH),
                ("computed", SHORT.replace('model="claude-haiku-5-5"', "model=MODEL"), GRAPH),
                ("setting", SHORT.replace("Effort.LOW", "Effort(level)"), GRAPH),
                ("other-setting", SHORT.replace("effort=Effort.LOW", "max_tokens=5"), GRAPH),
                ("spread", SHORT.replace("effort=Effort.LOW", "**more"), GRAPH),
                ("method", SHORT, GRAPH.replace("paste(step)", "paste(step, method='ctrl-v')")),
                ("two-nodes", SHORT, GRAPH.replace("deliver =", "other = node('more.py', step)\ndeliver =")),
                ("elsewhere", SHORT, GRAPH.replace("clean.py", "../step/clean.py"))):
            with self.subTest(name):
                self.assertIsNone(redraw.recipe(self.write(name, node, graph)))
        self.assertIsNotNone(redraw.recipe(self.write("plain", SHORT)))

    @COCONUT
    def test_a_node_that_another_graph_runs_is_not_taken_away(self):
        folder = self.write("short", SHORT)
        other = self.write("other", "def process(said: str) -> str:\n    return said\n", GRAPH.replace("clean.py", "../short/clean.py"))
        redraw.apply(self.home, redraw.review(self.home))
        self.assertEqual((folder / "clean.py").read_text(), SHORT)
        self.assertFalse((other / store.ENTRY).exists())

    @COCONUT
    def test_a_failure_halfway_puts_every_file_back(self):
        folders = [self.write("one", SHORT), self.write("two", LONG)]
        contents = lambda: {p: p.read_text() for f in folders for p in f.iterdir()}  # noqa: E731
        before, real, count = contents(), redraw.put, iter(range(9))

        def put(path, *rest):
            if next(count) == 3:
                raise OSError("The disk is full.")
            real(path, *rest)
        with patch.object(redraw, "put", put), self.assertRaises(OSError):
            redraw.apply(self.home, redraw.review(self.home))
        self.assertEqual(contents(), before)

    def test_a_file_that_changed_since_it_was_read_is_not_drawn(self):
        folder = self.write("short", SHORT)
        found = redraw.review(self.home)
        (folder / "clean.py").write_text(SHORT.replace("haiku", "opus"))
        with patch.object(store, "python", return_value="x"), self.assertRaises(ValueError):
            redraw.apply(self.home, found)
        self.assertFalse((folder / store.ENTRY).exists())
