"""Feed synthetic replies through the same review, worker and save paths as Studio."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import author, library, models, studio, syntax, worker
from ..service.pipeline import Home

FUNCTION = 'def process(v): return v.with_text(" ".join((v.text or "").split()))\n'


def graph(*files):
    lines, prev = ["said = source()"], "said"
    for i, file in enumerate(files):
        lines.append(f'n{i} = node("{file}", {prev})')
        prev = f"n{i}"
    return syntax.HEADER + "\n".join(lines) + f"\ndeliver = paste({prev})\nprocess = graph()\n" + syntax.FOOTER


def answer(changes, summary="Add a heading after trimming."):
    return json.dumps(dict(summary=summary, files=changes))


class Authoring(unittest.TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.home.ensure()
        self.root = self.home.presets
        self.book = self.processor("Book", {"edit.py": FUNCTION})
        self.mail = self.processor("Mail", {
            "sign.py": 'from gruve.post import prompt\ndef process(v): return v.with_text(v.text + prompt("name.md"))\n',
            "name.md": " · S"})
        self.entry = studio.open_file(self.root, self.book/"main.graph.py")
        self.edit = studio.open_file(self.root, self.book/"edit.py")
        self.opened = {d.path: d for d in (self.entry, self.edit)}
        self.context = author.collect(self.root, [self.book], self.opened)
        self.generation = {
            "Book/main.graph.py": graph("edit.py", "heading.py"),
            "Book/heading.py": 'from gruve.post import prompt\ndef process(v): return v.with_text(prompt("header.md") + v.text)\n',
            "Book/header.md": "Journal · ",
        }
        self.diary = {
            "Diary/main.graph.py": graph("stamp.py"),
            "Diary/stamp.py": 'from gruve.post import prompt\ndef process(v): return v.with_text(prompt("prefix.md") + v.text)\n',
            "Diary/prefix.md": "Today · ",
        }

    def processor(self, name, files):
        folder = self.root/name
        folder.mkdir()
        for file, text in files.items():
            (folder/file).write_text(text)
        entry = folder/"main.graph.py"
        entry.write_text(graph(*(f for f in files if f.endswith(".py"))))
        entry.chmod(0o700)
        return folder

    def run_draft(self, entry, text):
        docs = studio.related(self.root, entry, self.opened, testing=True)
        return docs, asyncio.run(worker.launch(self.root, entry.path, text, draft=entry.source,
                                               linked={d.path: d.source for d in docs[1:]}))["delivery"]

    def test_attach_a_folder_and_a_file_elsewhere_then_review_test_and_save(self):
        (self.book/"memory.json").write_text("PRIVATE")
        (self.book/".hidden.py").write_text("PRIVATE")
        (self.book/"link.md").symlink_to(self.book/"memory.json")
        (self.book/"nested").mkdir()
        (self.book/"nested"/"deep.md").write_text("PRIVATE")
        self.edit.edit(FUNCTION.replace("v.text or", "v.text.upper() or"))
        context = author.collect(self.root, [self.book, self.mail/"sign.py", self.book/"edit.py"], self.opened)
        self.assertEqual(context.targets, (self.book, self.mail/"sign.py", self.book/"edit.py"))
        self.assertEqual([context.name(p) for p in context.files], ["Book/main.graph.py", "Book/edit.py", "Mail/sign.py"])
        payload = context.payload("Add a heading")
        self.assertNotIn("PRIVATE", payload)
        self.assertIn("v.text.upper()", payload)
        self.assertEqual(json.loads(payload)["attached"], ["Book/", "Mail/sign.py", "Book/edit.py"])
        reply = self.generation | {
            "Mail/sign.py": 'from gruve.post import prompt\ndef process(v): return v.with_text(v.text + prompt("close.md"))\n',
            "Mail/close.md": " · Bye"}
        with patch.object(models, "ask", return_value=answer(reply)) as call:
            draft = asyncio.run(author.generate(models.LUNA, context, payload))
        self.assertIn("main.graph.py", call.await_args.kwargs["instructions"])
        self.assertIn("def process", call.await_args.kwargs["instructions"])
        self.assertEqual(draft.created, ())
        self.assertEqual(len(self.opened), 2)
        self.assertIn('+n1 = node("heading.py", n0)', draft.diff(self.entry.path))
        self.assertIn("--- /dev/null\n+++ Mail/close.md\n", draft.diff(self.mail/"close.md"))
        draft.stage(self.opened)
        self.assertEqual(len(self.opened), 6)
        self.assertFalse((self.book/"header.md").exists())
        self.assertNotIn("heading", self.entry.path.read_text())
        self.opened[self.book/"header.md"].edit("Chapter · ")
        docs, delivery = self.run_draft(self.entry, " hello  world")
        self.assertEqual(delivery, "Chapter · HELLO WORLD")
        self.assertFalse((self.book/"heading.py").exists())
        library.save_many(self.home, {d.path: (d.source, d.stamp) for d in docs}, entry=self.entry.path)
        self.assertEqual((self.book/"header.md").read_text(), "Chapter · ")
        self.assertEqual(self.entry.path.stat().st_mode & 0o777, 0o700)
        self.assertEqual(asyncio.run(worker.launch(self.root, self.entry.path, " done"))["delivery"], "Chapter · DONE")
        mail = studio.open_file(self.root, self.mail/"main.graph.py")
        self.assertEqual(self.run_draft(mail, "Hi")[1], "Hi · Bye")

    def test_nothing_attached_creates_a_post_processor_that_a_second_turn_refines(self):
        opened = {}
        context = author.collect(self.root, [], opened)
        self.assertEqual((context.targets, context.files), ((), {}))
        self.assertEqual(json.loads(context.payload("Make a diary")), dict(request="Make a diary", attached=[], files={}))
        first = author.parse(context, answer(self.diary, "Created Diary."))
        folder = self.root/"Diary"
        self.assertEqual(first.created, (folder,))
        self.assertTrue(first.diff(folder/"prefix.md").endswith("+Today · \n\\ No newline at end of file\n"))
        first.stage(opened)
        self.assertFalse(folder.exists())
        self.assertEqual(set(opened), {folder/"main.graph.py", folder/"stamp.py", folder/"prefix.md"})
        self.assertTrue(all(d.pending and d.dirty for d in opened.values()))
        self.assertTrue(opened[folder/"main.graph.py"].graph)

        opened[folder/"prefix.md"].edit("Now · ")
        second = author.collect(self.root, [folder], opened)
        self.assertEqual(list(second.files), [folder/"main.graph.py", folder/"prefix.md", folder/"stamp.py"])
        payload = json.loads(second.payload("Shout it", [("Make a diary", first.summary)]))
        self.assertEqual(payload["previous"], [dict(request="Make a diary", summary="Created Diary.")])
        self.assertEqual(payload["files"]["Diary/prefix.md"], "Now · ")
        reply = {"Diary/main.graph.py": graph("stamp.py", "shout.py"),
                 "Diary/shout.py": "def process(v): return v.map(str.upper)\n"}
        refined = author.parse(second, answer(reply))
        self.assertEqual(refined.created, ())
        refined.stage(opened)
        self.assertEqual(len(opened), 4)
        self.assertFalse(folder.exists())
        with self.assertRaises(ValueError):
            author.parse(second, answer({"Diary/main.graph.py": graph("stamp.py", "absent.py")}))

    def test_copy_an_attached_post_processor_under_a_new_name(self):
        copy = {name.replace("Book/", "Book fast/"): text for name, text in self.generation.items()}
        copy["Book fast/edit.py"] = FUNCTION
        draft = author.parse(self.context, answer(copy | {"Book/edit.py": FUNCTION + "# kept\n"}))
        self.assertEqual(draft.created, (self.root/"Book fast",))
        draft.stage(self.opened)
        self.assertTrue(self.edit.dirty)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 6)

    def test_earlier_turns_are_sent_oldest_first_and_count_toward_the_limit(self):
        turns = [("First", "Did one."), ("Second", "Did two.")]
        payload = json.loads(self.context.payload("Third", turns))
        self.assertEqual([t["request"] for t in payload["previous"]], ["First", "Second"])
        self.assertNotIn("previous", json.loads(self.context.payload("Only")))
        for bad in ([("First",)], [("First", None)], ["ab"[:1]]):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.context.payload("Third", bad)
        with self.assertRaisesRegex(ValueError, "Too much"):
            self.context.payload("Third", [("First", "x" * author.LIMIT)])
        with self.assertRaises(ValueError):
            self.context.payload(" ")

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

    def test_files_and_folders_appearing_during_review_cannot_be_overwritten(self):
        draft = author.parse(self.context, answer(self.generation))
        (self.book/"header.md").write_text("My own")
        with self.assertRaises(FileExistsError):
            draft.stage(self.opened)
        created = author.parse(author.collect(self.root, [], {}), answer(self.diary))
        (self.root/"Diary").mkdir()
        with self.assertRaises(FileExistsError):
            created.stage(self.opened)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)

    def test_proposals_outside_what_was_attached_cannot_be_staged(self):
        (self.root/"foreign.py").write_text(FUNCTION)
        (self.book/"notes.md").write_text("Mine")
        (self.mail/"spare.md").write_text("Mine")
        entry = self.generation["Book/main.graph.py"]
        for changes in (
                {"Book/../other.py": FUNCTION}, {"/tmp/name.md": "text"}, {"../escape.md": "text"}, {"": "text"},
                {"foreign.py": FUNCTION}, {"loose.py": FUNCTION},
                {"Book/.hidden.md": "text"}, {".Hidden/main.graph.py": graph()},
                {"Book/data.json": "{}"}, {"Book/empty.md": ""}, {"Book/nested/deep.md": "text"},
                {"Mail/name.md": "Other"}, {"Mail/more.md": "text"}, {"Mail/main.graph.py": graph("sign.py")},
                {"Mail/sub/main.graph.py": graph()},
                {"Book/unlinked.py": FUNCTION}, {"Book/edit.py": "def process("}, {"Book/edit.py": "x = 1\n"},
                {"Book/edit.py": 'from gruve.post import prompt\ndef process(v): return prompt("../../outside.md")'},
                {"Book/edit.py": 'from gruve.post import prompt\ndef process(v): return prompt("absent.md")'},
                {"Book/main.graph.py": entry},
                {"Book/main.graph.py": FUNCTION},
                {"Book/main.graph.py": graph("edit.py").removeprefix("#!/usr/bin/env python3\n")},
                {"Book/main.graph.py": graph("edit.py").removesuffix(syntax.FOOTER)},
                {"Diary/stamp.py": FUNCTION}, {"Diary/main.graph.py": FUNCTION, "Diary/stamp.py": FUNCTION},
                {"Diary/main.graph.py": graph("stamp.py")},
                self.diary | {"Diary/unused.md": "text"}, self.diary | {"Diary/more/deep.md": "text"},
                {"none/main.graph.py": graph()}):
            with self.subTest(paths=list(changes)), self.assertRaises((ValueError, FileExistsError)):
                author.parse(self.context, answer(changes))
        for changes in ({name.replace("Diary/", "Mail/"): text for name, text in self.diary.items()},
                        {"Book/main.graph.py": self.generation["Book/main.graph.py"], "Book/heading.py": FUNCTION,
                         "Book/notes.md": "Theirs"}):
            with self.subTest(paths=list(changes)), self.assertRaises(FileExistsError):
                author.parse(self.context, answer(changes))
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)
        for reply in ('{"summary":"a","files":{},"files":{}}', answer({"Book/header.md": None}),
                      '{"files":[],"summary":"Hi"}', "Just some words"):
            with self.assertRaises(ValueError):
                author.parse(self.context, reply)
        question = author.parse(self.context, answer({}, "It trims spaces."))
        self.assertEqual((question.summary, question.changes, question.created), ("It trims spaces.", {}, ()))

    def test_one_attached_file_can_change_and_gain_a_linked_prompt_without_running(self):
        context = author.collect(self.root, [self.edit.path], self.opened)
        self.assertEqual(list(context.files), [self.edit.path])
        with self.assertRaisesRegex(FileExistsError, "main.graph.py already exists"):
            author.parse(context, answer(self.generation))
        sentinel = self.book/"untouched"
        code = (f"from pathlib import Path\nPath({str(sentinel)!r}).touch()\nfrom gruve.post import prompt\n"
                'def process(v): return v.with_text(prompt("tone.md") + v.text)\n')
        proposal = author.parse(context, answer({"Book/edit.py": code, "Book/tone.md": "Calm · "}))
        proposal.stage(self.opened)
        self.assertFalse(sentinel.exists())
        self.assertEqual(self.edit.source, code)
        self.assertNotEqual(self.edit.path.read_text(), code)
        self.assertTrue(self.opened[self.book/"tone.md"].pending)

    def test_attachment_limits_and_missing_or_read_only_targets(self):
        for i in range(47):
            (self.book/f"note{i}.md").write_text("n")
        with self.assertRaisesRegex(ValueError, "48"):
            author.collect(self.root, [self.book], self.opened)
        (self.mail/"big.txt").write_text("x" * author.LIMIT)
        with self.assertRaisesRegex(ValueError, "fewer"):
            author.collect(self.root, [self.mail], {})
        (self.root/"Data").mkdir()
        (self.root/"Data"/"table.json").write_text("{}")
        for targets in ([self.root/"Gone"], [self.root], [self.root.parent], [self.root/"Data"/"table.json"],
                        [self.book/"gone.md"/"x"]):
            with self.subTest(targets=targets), self.assertRaises((ValueError, OSError)):
                author.collect(self.root, targets, {})
        self.assertEqual(author.collect(self.root, [self.root/"Data"], {}).files, {})
        example = studio.open_file(self.root, self.mail/"name.md", readonly=True)
        with self.assertRaisesRegex(ValueError, "writable copy"):
            author.collect(self.root, [self.mail/"name.md"], {example.path: example})
