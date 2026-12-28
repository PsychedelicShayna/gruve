"""The examples and the editor produce files that the recorder can use directly."""
import asyncio
import os
from pathlib import Path
import tempfile
import unittest

from . import studio, syntax, worker
from .diagram import Wire
from ..service import choices, reprocess
from ..service.pipeline import Home
from ..shape.filters import gallery


class Documents(unittest.TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.home.ensure()
        self.root = self.home.presets

    def test_one_source_for_canvas_runtime_and_recorder(self):
        script = self.root / "edit.py"
        script.write_text("def process(value): return value.map(str.title)\n")
        doc = studio.from_processor(self.root, None)
        start = doc.source
        diagram, name = studio.insert(syntax.read(start).diagram, script.name, "said")
        self.assertEqual(diagram.outputs, ("deliver",))
        self.assertEqual(diagram.names["deliver"].wires, (Wire(name),))
        doc.edit(syntax.read(start).write(diagram), focus=name)
        self.assertTrue(doc.dirty)
        doc.undo()
        self.assertEqual(doc.source, start)
        doc.undo(redo=True)
        doc.save(self.home)
        self.assertTrue(os.access(doc.path, os.X_OK))
        self.assertFalse(doc.dirty)
        self.assertEqual(studio.open_file(self.root, doc.path).source, doc.source)
        choice = choices.review(self.home, doc.name)
        self.assertEqual(choice["step_info"][0]["kind"], "graph")
        rows = gallery.catalog(self.home)
        self.assertFalse(next(row for row in rows if row["name"] == doc.name)["error"])
        plan = reprocess.inspect(self.home, doc.name)
        self.assertEqual(asyncio.run(reprocess.process(self.home, plan, "two words"))[0], "Two Words")
        self.assertIsNone(self.home.preset())

    def test_existing_profile_is_only_a_view_until_saved(self):
        self.home.select_preset("cleanup-haiku")
        doc = studio.from_processor(self.root, self.home.preset())
        self.assertTrue(doc.pending)
        self.assertFalse(doc.path.exists())
        self.assertEqual(doc.adapter, "cleanup-haiku")
        self.assertEqual(syntax.read(doc.source).diagram.names["cleanup"].path, "cleanup-haiku/10-cleanup.py")
        doc.save(self.home)
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(choices.review(self.home, doc.path.name)["step_info"][0]["providers"], ("Anthropic",))

    def test_two_local_examples_are_real_reusable_programs(self):
        for key, (_, sample) in studio.DEMOS.items():
            file = studio.example_copy(self.home, "copy-" + key, key)
            self.assertTrue(file.is_file())
            self.assertIn(file.name, self.home.processor_names())
            self.assertNotIn("copy-" + key, self.home.processor_names())
            self.assertIn("copy-" + key, self.home.preset_names())
            result = asyncio.run(worker.launch(self.root, file, sample))
            original = asyncio.run(worker.launch(studio.EXAMPLES, studio.EXAMPLES/(key+".post.py"), sample))
            self.assertEqual(result["values"], original["values"])
            self.assertEqual(result["delivery"], original["delivery"])
            if key == "inbox":
                self.assertEqual([v["ports"] for v in result["values"]], [["calendar"], ["calendar"], ["note"]])
                self.assertIsNone(result["delivery"])
            else:
                self.assertEqual(result["delivery"], "# The lighthouse archive\n\nOpen questions\n"
                                 "- Who drew the harbor?\n- Was it built in winter?")
        with self.assertRaises(FileExistsError):
            studio.example_copy(self.home, "copy-reading-card")
        with self.assertRaises(ValueError):
            studio.example_copy(self.home, "..")
        with self.assertRaises(ValueError):
            studio.example_copy(self.home, "works", "../bad")
