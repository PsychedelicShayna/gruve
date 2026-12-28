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
        self.assertEqual(diagram.outputs, ())
        self.assertEqual(diagram.returns, ("deliver",))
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

    def test_existing_profile_opens_the_executable_instead_of_unsaved_wiring(self):
        self.home.select_preset("cleanup-haiku")
        doc = studio.from_processor(self.root, self.home.preset())
        self.assertFalse(doc.pending)
        self.assertFalse(doc.graph)
        self.assertEqual(doc.path, self.root/"cleanup-haiku"/"10-cleanup.py")
        self.assertEqual(doc.source, doc.path.read_text())
        self.assertEqual(doc.owner, "cleanup-haiku")
        new = studio.make_processor(self.home, "New graph", use=doc.path)
        self.assertTrue(new.graph)
        self.assertEqual(syntax.read(new.source).diagram.names["cleanup"].path, "cleanup-haiku/10-cleanup.py")
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(choices.review(self.home, new.path.name)["step_info"][0]["providers"], ("Anthropic",))

    def test_a_new_processor_is_an_entry_and_one_named_function(self):
        (self.root/"group").mkdir()
        self.assertNotIn("group", self.home.processor_names())
        doc = studio.make_processor(self.home, "Speak clearly", folder=self.root/"group")
        function = self.root/"group"/"Speak clearly.py"
        self.assertTrue(doc.graph)
        self.assertEqual(syntax.read(doc.source).diagram.names[doc.focus].path, "group/Speak clearly.py")
        self.assertTrue(os.access(doc.path, os.X_OK))
        self.assertFalse(os.access(function, os.X_OK))
        self.assertNotIn("group", self.home.processor_names())
        self.assertEqual(studio.direct_file(self.root, doc.name), doc.path)
        self.assertFalse(studio.owner_of(self.root, function))
        plan = reprocess.inspect(self.home, doc.name)
        self.assertEqual(asyncio.run(reprocess.process(self.home, plan, "a  new   phrase"))[0], "a new phrase")
        self.assertIsNone(self.home.preset())
        with self.assertRaises(FileExistsError):
            studio.make_processor(self.home, "Speak clearly")
        self.assertFalse((self.root/"Speak clearly.py").exists())

    def test_no_file_is_left_by_dangling_reference(self):
        child = self.root/"broken.py"
        child.write_text("from gruve.post import prompt\ndef process(v): return v.with_text(prompt('missing.md'))")
        with self.assertRaises(FileNotFoundError):
            studio.make_processor(self.home, "Test", use=child)
        self.assertFalse((self.root/"Test.post.py").exists())

    def test_linked_edits_rollback_together(self):
        from .library import save_many
        doc = studio.make_processor(self.home, "draft")
        child = studio.open_file(self.root, self.root/"draft.py")
        child.edit(child.source.replace("split", "rsplit"))
        doc.edit(doc.source + "# changed\n")
        opened = {d.path:d for d in (doc, child)}
        self.assertEqual(studio.related(self.root, doc, opened), [doc, child])
        from .files import identity
        from ..shape.filters import library
        from unittest.mock import patch
        replace = library.rename
        def fail(old, new, **kwargs):
            if new == child.path:
                self.assertEqual(doc.path.read_text(), doc.source)
                raise OSError("second write failed")
            replace(old, new, **kwargs)
        changes = {d.path:(d.source, d.stamp) for d in (doc, child)}
        child.edit("def still_writing(v): return v")
        with self.assertRaisesRegex(ValueError, "draft.py"):
            save_many(self.home, {d.path:(d.source, d.stamp) for d in (doc, child)}, entry=doc.path)
        self.assertEqual(identity(doc.path), doc.stamp)
        self.assertEqual(identity(child.path), child.stamp)
        with patch.object(library, "rename", fail), self.assertRaisesRegex(OSError, "second write failed"):
            save_many(self.home, changes, entry=doc.path)
        self.assertEqual(child.path.read_text(), child.original)
        self.assertEqual(doc.path.read_text(), doc.original)

    def test_insert_on_an_existing_wire_keeps_the_port_and_removing_it_reconnects_the_ends(self):
        before = syntax.read((studio.EXAMPLES/"inbox.post.py").read_text()).diagram
        after, new = studio.insert(before, "wrap.py", ("notes", 0))
        self.assertEqual(after.names[new].wires, before.names["notes"].wires)
        self.assertEqual(after.names["notes"].wires, (Wire(new),))
        self.assertEqual(after.outputs, before.outputs)
        self.assertEqual(studio.remove_node(after, new), before)
        with self.assertRaisesRegex(ValueError, "branch"):
            studio.insert(before, "wrap.py", "sort")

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
