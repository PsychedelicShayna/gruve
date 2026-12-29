"""Feed synthetic replies through the same review, worker and save paths as Studio."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import author, library, models, studio, syntax, worker
from ..service.pipeline import Home


def answer(changes):
    return json.dumps(dict(summary="Add a heading after trimming.", files=changes))


class Authoring(unittest.TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.home.ensure()
        self.root = self.home.presets
        self.entry = studio.make_processor(self.home, "Book")
        self.folder = self.entry.path.parent
        self.edit = studio.open_file(self.root, self.folder/"edit.py")
        self.opened = {d.path: d for d in (self.entry, self.edit)}
        self.context = author.collect(self.root, self.entry, self.opened, whole=True)
        self.generation = {
            "Book/main.post.py": syntax.HEADER + """said = source()
trim = node("edit.py", said)
heading = node("heading.py", trim)
deliver = paste(heading)
process = graph()
""" + syntax.FOOTER,
            "Book/heading.py": 'from gruve.post import prompt\ndef process(v): return v.with_text(prompt("header.md") + v.text)\n',
            "Book/header.md": "Journal · ",
        }

    def test_generate_review_edit_test_then_save_without_sending_unrelated_files(self):
        (self.folder/"memory.json").write_text("PRIVATE")
        self.edit.edit(self.edit.source.replace("text.split()", "text.upper().split()"))
        context = author.collect(self.root, self.entry, self.opened, whole=True)
        payload = context.payload("Add a heading")
        with patch.object(models, "ask", return_value=answer(self.generation)) as call:
            draft = asyncio.run(author.generate(models.LUNA, context, payload))
        self.assertNotIn("PRIVATE", payload)
        self.assertIn("text.upper()", payload)
        self.assertIn("def process", call.await_args.kwargs["instructions"])
        self.assertEqual(len(self.opened), 2)
        self.assertIn('+heading = node(', draft.diff(self.entry.path))
        draft.stage(self.opened)
        self.assertFalse((self.folder/"header.md").exists())
        self.assertNotIn("heading", self.entry.path.read_text())
        self.opened[self.folder/"header.md"].edit("Chapter · ")
        docs = studio.related(self.root, self.entry, self.opened, testing=True)
        self.assertEqual(len(docs), 4)
        linked = {d.path: d.source for d in docs[1:]}
        out = asyncio.run(worker.launch(self.root, self.entry.path, " hello  world", draft=self.entry.source, linked=linked))
        self.assertEqual(out["delivery"], "Chapter · HELLO WORLD")
        self.assertFalse((self.folder/"heading.py").exists())
        library.save_many(self.home, {d.path: (d.source, d.stamp) for d in docs}, entry=self.entry.path)
        self.assertEqual((self.folder/"header.md").read_text(), "Chapter · ")
        self.assertIsNone(self.home.preset())
        self.assertEqual(asyncio.run(worker.launch(self.root, self.entry.path, " done"))["delivery"], "Chapter · DONE")

    def test_twelve_functions_then_a_manual_edit_and_a_shorter_graph(self):
        def entry(count):
            lines = ["said = source()"]
            prev = "said"
            for i in range(count):
                lines.append(f'n{i} = node("step{i}.py", {prev})')
                prev = f"n{i}"
            return syntax.HEADER + "\n".join(lines) + f"\ndeliver = paste({prev})\nprocess = graph()\n" + syntax.FOOTER

        additions = {"Book/main.post.py": entry(12)}
        for i in range(12):
            additions[f"Book/step{i}.py"] = f'def process(v): return v.with_text(v.text + " {i}")\n'
        author.parse(self.context, answer(additions)).stage(self.opened)
        self.opened[self.folder/"step1.py"].edit('def process(v): return v.with_text(v.text + " one")\n')
        second = author.collect(self.root, self.entry, self.opened, whole=True)
        self.assertEqual(len(second.files), 13)
        self.assertIn(" one", second.payload("Combine the last four steps."))
        reply = answer({"Book/main.post.py": entry(9),
                        "Book/step8.py": 'def process(v): return v.with_text(v.text + " 8 9 10 11")\n'})
        author.parse(second, reply).stage(self.opened)
        members = studio.related(self.root, self.entry, self.opened, testing=True)
        self.assertEqual(len(members), 10)
        out = asyncio.run(worker.launch(self.root, self.entry.path, "Notes", draft=self.entry.source,
                                        linked={d.path: d.source for d in members[1:]}))
        self.assertEqual(out["delivery"], "Notes 0 one 2 3 4 5 6 7 8 9 10 11")
        self.assertEqual(len(list(self.folder.iterdir())), 2)

    def test_preserve_manual_edits_and_concurrent_external_changes(self):
        draft = author.parse(self.context, answer(self.generation))
        self.edit.edit(self.edit.source + "\n# mine")
        with self.assertRaisesRegex(ValueError, "changed"):
            draft.stage(self.opened)
        self.assertTrue(self.edit.source.endswith("# mine"))
        self.edit.edit(self.edit.original)
        self.edit.path.write_text("# changed on disk")
        with self.assertRaisesRegex(ValueError, "changed"):
            draft.stage(self.opened)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)

    def test_new_file_appearing_during_review_cannot_be_overwritten(self):
        draft = author.parse(self.context, answer(self.generation))
        (self.folder/"header.md").write_text("My own")
        with self.assertRaises(FileExistsError):
            draft.stage(self.opened)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)

    def test_invalid_or_unlinked_changes_cannot_be_staged(self):
        (self.root/"foreign.py").write_text(studio.STARTER)
        for changes in ({"Book/../other.py": studio.STARTER}, {"/tmp/name.md": "text"},
                        {"foreign.py": studio.STARTER}, {"Book/other.post.py": studio.STARTER},
                        {"Book/.hidden": "text"}, {"Book/main.post.py": studio.STARTER},
                        {"Book/unlinked.py": studio.STARTER}, {"Book/edit.py": "def process("},
                        {"Book/edit.py": 'from gruve.post import prompt\ndef process(v): return prompt("../foreign.py")'},
                        {"Book/main.post.py": self.generation["Book/main.post.py"]}):
            with self.subTest(paths=list(changes)), self.assertRaises(ValueError):
                author.parse(self.context, answer(changes))
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)
        for reply in ('{"summary":"a","files":{},"files":{}}', answer({"Book/header.md": None}),
                      '{"files":[],"summary":"Hi"}', "Just some words"):
            with self.assertRaises(ValueError):
                author.parse(self.context, reply)

    def test_single_file_cannot_rewire_or_add_files_and_never_executes_code(self):
        context = author.collect(self.root, self.edit, self.opened)
        self.assertEqual(list(context.files), [self.edit.path])
        with self.assertRaises(ValueError):
            author.parse(context, answer(self.generation))
        with self.assertRaisesRegex(ValueError, "whole graph"):
            author.parse(context, answer({"Book/edit.py": self.generation["Book/heading.py"]}))
        sentinel = self.folder/"untouched"
        code = f"from pathlib import Path\nPath({str(sentinel)!r}).touch()\n" + studio.STARTER
        proposal = author.parse(context, answer({"Book/edit.py": code}))
        proposal.stage(self.opened)
        self.assertFalse(sentinel.exists())
        self.assertEqual(self.edit.source, code)
        self.assertNotEqual(self.edit.path.read_text(), code)
