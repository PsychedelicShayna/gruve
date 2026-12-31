"""Feed synthetic replies through the same review, worker and save paths as Studio."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import author, models, studio, syntax, worker
from ..service.pipeline import Home

FUNCTION = 'def process(v) -> Transcript: return v.with_text(" ".join((v.text or "").split()))\n'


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
            "sign.py": 'from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(v.text + prompt("name.md"))\n',
            "name.md": " · S"})
        self.entry = studio.open_file(self.root, self.book/"main.graph.py")
        self.edit = studio.open_file(self.root, self.book/"edit.py")
        self.opened = {d.path: d for d in (self.entry, self.edit)}
        self.context = author.collect(self.root, [self.book], self.opened)
        self.generation = {
            "Book/main.graph.py": graph("edit.py", "heading.py"),
            "Book/heading.py": 'from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(prompt("header.md") + v.text)\n',
            "Book/header.md": "Journal · ",
        }
        self.diary = {
            "Diary/main.graph.py": graph("stamp.py"),
            "Diary/stamp.py": 'from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(prompt("prefix.md") + v.text)\n',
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

    def collect(self, *targets):
        return author.collect(self.root, targets, self.opened)

    def refuse(self, context, changes, message):
        before = {path: doc.source for path, doc in self.opened.items()}
        with self.subTest(files=list(changes)), self.assertRaisesRegex(ValueError, message):
            author.parse(context, answer(changes))
        self.assertEqual({path: doc.source for path, doc in self.opened.items()}, before)

    def run_draft(self, entry, text, opened=None):
        """The same call as Run test, with every linked draft and nothing saved."""
        docs = studio.related(self.root, entry, self.opened if opened is None else opened, testing=True)
        return asyncio.run(worker.launch(self.root, entry.path, text, draft=entry.source,
                                         linked={d.path: d.source for d in docs[1:]}))["delivery"]

    def run_saved(self, folder, text):
        return asyncio.run(worker.launch(self.root, folder/"main.graph.py", text))["delivery"]

    def test_attach_a_folder_and_a_file_elsewhere_then_review_test_and_save(self):
        (self.book/"memory.json").write_text("PRIVATE")
        (self.book/".hidden.py").write_text("PRIVATE")
        (self.book/"link.md").symlink_to(self.book/"memory.json")
        (self.book/"nested").mkdir()
        (self.book/"nested"/"deep.md").write_text("PRIVATE")
        self.edit.edit(FUNCTION.replace("v.text or", "v.text.upper() or"))
        context = self.collect(self.book, self.mail/"sign.py", self.book/"edit.py")
        self.assertEqual(context.targets, (self.book, self.mail/"sign.py", self.book/"edit.py"))
        self.assertEqual([context.name(p) for p in context.files], ["Book/main.graph.py", "Book/edit.py", "Mail/sign.py"])
        payload = context.payload("Add a heading")
        self.assertNotIn("PRIVATE", payload)
        self.assertIn("v.text.upper()", payload)
        self.assertEqual(json.loads(payload)["attached"], ["Book/", "Mail/sign.py", "Book/edit.py"])
        reply = self.generation | {
            "Mail/sign.py": 'from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(v.text + prompt("close.md"))\n',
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
        self.assertEqual(self.run_draft(self.entry, " hello  world"), "Chapter · HELLO WORLD")
        self.assertEqual(self.run_draft(studio.open_file(self.root, self.mail/"main.graph.py"), "Hi"), "Hi · Bye")
        self.assertFalse((self.book/"heading.py").exists())
        self.assertEqual(author.save(self.home, self.opened.values()), ())
        self.assertFalse(any(d.dirty or d.pending or d.outdated for d in self.opened.values()))
        self.assertEqual((self.book/"header.md").read_text(), "Chapter · ")
        self.assertEqual(self.entry.path.stat().st_mode & 0o777, 0o700)
        self.assertEqual((self.book/"heading.py").stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.run_saved(self.book, " done"), "Chapter · DONE")
        self.assertEqual(self.run_saved(self.mail, "Hi"), "Hi · Bye")

    def test_twelve_functions_then_a_manual_edit_and_a_shorter_graph(self):
        steps = [f"step{i}.py" for i in range(12)]
        additions = {"Book/main.graph.py": graph(*steps)}
        for i, step in enumerate(steps):
            additions["Book/" + step] = f'def process(v) -> Transcript: return v.with_text(v.text + " {i}")\n'
        author.parse(self.context, answer(additions)).stage(self.opened)
        self.opened[self.book/"step1.py"].edit('def process(v) -> Transcript: return v.with_text(v.text + " one")\n')
        second = self.collect(self.book)
        self.assertEqual(len(second.files), 14)
        self.assertIn(" one", second.payload("Combine the last four steps."))
        reply = {"Book/main.graph.py": graph(*steps[:9]),
                 "Book/step8.py": 'def process(v) -> Transcript: return v.with_text(v.text + " 8 9 10 11")\n'}
        author.parse(second, answer(reply)).stage(self.opened)
        self.assertEqual(self.run_draft(self.entry, "Notes"), "Notes 0 one 2 3 4 5 6 7 8 9 10 11")
        self.assertEqual(len(list(self.book.iterdir())), 2)

    def test_create_from_nothing_save_it_then_attach_and_refine_it(self):
        opened = {}
        context = author.collect(self.root, [], opened)
        self.assertEqual((context.targets, context.files), ((), {}))
        self.assertEqual(json.loads(context.payload("Make a diary")), dict(request="Make a diary", attached=[], files={}))
        first = author.parse(context, answer(self.diary, "Created Diary."))
        folder = self.root/"Diary"
        entry = folder/"main.graph.py"
        self.assertEqual(first.created, (folder,))
        self.assertTrue(first.diff(folder/"prefix.md").endswith("+Today · \n\\ No newline at end of file\n"))
        first.stage(opened)
        self.assertFalse(folder.exists())
        self.assertEqual(set(opened), {entry, folder/"stamp.py", folder/"prefix.md"})
        self.assertTrue(all(d.pending and d.dirty for d in opened.values()))
        self.assertEqual(self.run_draft(opened[entry], "rain", opened), "Today · rain")
        self.assertFalse(folder.exists())

        # Hand the drafts over with the graph last. The save must not depend on their order.
        self.assertEqual(author.save(self.home, reversed(list(opened.values()))), (folder,))
        self.assertEqual(entry.stat().st_mode & 0o777, 0o700)
        self.assertEqual((folder/"stamp.py").stat().st_mode & 0o777, 0o600)
        self.assertEqual(studio.owner_of(self.root, entry), "Diary")
        self.assertEqual(studio.from_processor(self.root, "Diary").path, entry)
        self.assertIsNone(self.home.preset())
        self.assertFalse(any(d.dirty or d.pending or d.outdated for d in opened.values()))
        self.assertEqual(self.run_saved(folder, "rain"), "Today · rain")
        self.assertEqual(author.save(self.home, opened.values()), ())

        opened[folder/"prefix.md"].edit("Now · ")
        second = author.collect(self.root, [folder], opened)
        self.assertEqual(list(second.files), [entry, folder/"prefix.md", folder/"stamp.py"])
        payload = json.loads(second.payload("Shout it", [("Make a diary", first.summary)]))
        self.assertEqual(payload["previous"], [dict(request="Make a diary", summary="Created Diary.")])
        self.assertEqual(payload["files"]["Diary/prefix.md"], "Now · ")
        reply = {"Diary/main.graph.py": graph("stamp.py", "shout.py"),
                 "Diary/shout.py": "def process(v) -> Transcript: return v.map(str.upper)\n"}
        refined = author.parse(second, answer(reply))
        self.assertEqual(refined.created, ())
        refined.stage(opened)
        self.assertEqual(self.run_saved(folder, "rain"), "Today · rain")
        self.assertEqual(author.save(self.home, opened.values()), ())
        self.assertEqual(self.run_saved(folder, "rain"), "NOW · RAIN")
        self.assertEqual(studio.owner_of(self.root, entry), "Diary")

    def test_refine_a_new_post_processor_before_it_is_saved(self):
        opened = {}
        author.parse(author.collect(self.root, [], opened), answer(self.diary)).stage(opened)
        folder = self.root/"Diary"
        second = author.collect(self.root, [folder], opened)
        self.assertEqual(len(second.files), 3)
        reply = {"Diary/main.graph.py": graph("stamp.py", "shout.py"),
                 "Diary/shout.py": "def process(v) -> Transcript: return v.map(str.upper)\n"}
        refined = author.parse(second, answer(reply))
        self.assertEqual(refined.created, ())
        refined.stage(opened)
        self.assertFalse(folder.exists())
        with self.assertRaisesRegex(ValueError, "The link to absent.py has no file"):
            author.parse(second, answer({"Diary/main.graph.py": graph("stamp.py", "absent.py")}))
        self.assertEqual(author.save(self.home, opened.values()), (folder,))
        self.assertEqual(self.run_saved(folder, "rain"), "TODAY · RAIN")

    def test_a_spoken_request_becomes_a_saved_draft_without_studio_or_a_review(self):
        self.home.select_preset("Book")
        context = author.collect(self.root, [self.mail], {})
        payload = context.payload("Make a diary like my mail one")
        with patch.object(models, "ask", return_value=answer(self.diary, "Created Diary.")):
            proposal = asyncio.run(author.generate(models.LUNA, context, payload))
        staged = {}
        proposal.stage(staged)
        self.assertEqual(author.save(self.home, staged.values()), proposal.created)
        self.assertEqual(proposal.created, (self.root/"Diary",))
        self.assertEqual(self.home.preset(), "Book")
        self.assertEqual(studio.owner_of(self.root, self.root/"Diary"/"main.graph.py"), "Diary")
        self.assertEqual(self.run_saved(self.root/"Diary", "rain"), "Today · rain")
        with patch.object(models, "ask", return_value=answer(self.diary)):
            again = author.collect(self.root, [], {})
            with self.assertRaisesRegex(ValueError, "Diary exists but is not attached"):
                asyncio.run(author.generate(models.LUNA, again, again.payload("Make a diary")))

    def test_a_failed_save_leaves_no_folder_and_keeps_the_drafts(self):
        opened = {}
        author.parse(author.collect(self.root, [], opened), answer(self.diary)).stage(opened)
        folder = self.root/"Diary"
        self.edit.edit(FUNCTION + "# mine\n")
        everything = [self.edit, *opened.values()]
        opened[folder/"stamp.py"].edit(self.diary["Diary/stamp.py"].replace("prefix.md", "gone.md"))
        with self.assertRaisesRegex(ValueError, "Diary uses a file that is missing"):
            author.save(self.home, everything)
        opened[folder/"stamp.py"].edit("def process(")
        with self.assertRaises(ValueError):
            author.save(self.home, everything)
        opened[folder/"stamp.py"].edit(self.diary["Diary/stamp.py"])
        self.edit.path.write_text(FUNCTION + "# theirs\n")
        with self.assertRaisesRegex(ValueError, "changed on disk"):
            author.save(self.home, everything)
        self.assertFalse(folder.exists())
        self.assertTrue(self.edit.dirty and all(d.pending for d in opened.values()))
        with self.assertRaisesRegex(ValueError, "existing folder"):
            author.save(self.home, [opened[folder/"prefix.md"]])
        self.assertEqual(author.save(self.home, opened.values()), (folder,))

    def test_copy_an_attached_post_processor_using_a_part_of_another(self):
        copy = {"Book fast/main.graph.py": graph("edit.py", "../Mail/sign.py"), "Book fast/edit.py": FUNCTION,
                "Notes/main.graph.py": graph("../Book fast/main.graph.py")}
        draft = author.parse(self.context, answer(copy | {"Book/edit.py": FUNCTION + "# kept\n"}))
        self.assertEqual(draft.created, (self.root/"Book fast", self.root/"Notes"))
        draft.stage(self.opened)
        self.assertTrue(self.edit.dirty)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(author.save(self.home, self.opened.values()), draft.created)
        self.assertEqual(self.run_saved(self.root/"Book fast", "a  b"), "a b · S")
        self.assertEqual(studio.owner_of(self.root, self.root/"Notes"/"main.graph.py"), "Notes")
        self.assertTrue(self.edit.path.read_text().endswith("# kept\n"))

    def test_a_file_can_be_added_now_and_wired_up_later(self):
        draft = author.parse(self.context, answer({"Book/tone.md": "Calm.", "Book/later.py": FUNCTION}))
        draft.stage(self.opened)
        author.save(self.home, self.opened.values())
        self.assertEqual((self.book/"tone.md").read_text(), "Calm.")
        self.assertEqual(self.run_saved(self.book, "a  b"), "a b")

    def test_an_attached_folder_can_become_a_post_processor(self):
        plain = self.root/"Plain"
        plain.mkdir()
        self.assertEqual(author.parse(self.collect(plain), answer({"Plain/main.graph.py": graph()})).created, (plain,))
        (plain/"edit.py").write_text(FUNCTION)
        draft = author.parse(self.collect(plain/"edit.py"), answer({"Plain/main.graph.py": graph("edit.py")}))
        self.assertEqual(draft.created, (plain,))
        (plain/"10-step.py").write_text("#!/usr/bin/env python3\n")
        (plain/"10-step.py").chmod(0o700)
        with self.assertRaisesRegex(ValueError, "already runs its own scripts"):
            draft.stage(self.opened)
        (plain/"10-step.py").unlink()
        draft.stage(self.opened)
        self.assertEqual(author.save(self.home, self.opened.values()), (plain,))
        self.assertEqual(studio.owner_of(self.root, plain/"main.graph.py"), "Plain")

    def test_unattached_drafts_resolve_links_but_are_never_sent_or_replaced(self):
        author.parse(self.context, answer(self.generation | self.diary)).stage(self.opened)
        context = self.collect(self.entry.path)
        self.assertEqual(list(context.files), [self.entry.path])
        self.assertNotIn("Journal", context.payload("Swap the two steps"))
        self.refuse(context, self.diary, "Diary exists but is not attached")
        self.refuse(context, {"Book/header.md": "Other"}, "Book/header.md exists but is not attached")
        self.refuse(self.collect(self.root/"Diary"/"stamp.py"), {"Diary/main.graph.py": graph()},
                    "Diary/main.graph.py exists but is not attached")
        author.parse(context, answer({"Book/main.graph.py": graph("heading.py", "edit.py")})).stage(self.opened)
        self.assertEqual(self.run_draft(self.entry, "a  b"), "Journal · a b")

    def test_a_link_that_was_already_broken_does_not_block_another_edit(self):
        broken = self.generation["Book/heading.py"]
        self.edit.edit(broken)
        context = self.collect(self.edit.path)
        author.parse(context, answer({"Book/edit.py": broken + "# Reads header.md\n"}))
        self.refuse(context, {"Book/edit.py": broken.replace("header", "footer")}, "footer.md has no file")
        self.refuse(self.collect(self.book), {"Book/main.graph.py": graph("edit.py", "edit.py")},
                    "Book/main.graph.py · header.md is missing")

    def test_earlier_turns_are_sent_oldest_first_and_count_toward_the_limit(self):
        turns = [("First", "Did one."), ("Second", "Did two.")]
        payload = json.loads(self.context.payload("Third", turns))
        self.assertEqual([t["request"] for t in payload["previous"]], ["First", "Second"])
        self.assertNotIn("previous", json.loads(self.context.payload("Only")))
        for bad in ([("First",)], [("First", None)], ["a"]):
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
        with self.assertRaisesRegex(ValueError, "Book/header.md exists"):
            draft.stage(self.opened)
        created = author.parse(author.collect(self.root, [], {}), answer(self.diary))
        (self.root/"Diary").mkdir()
        with self.assertRaisesRegex(ValueError, "Diary exists"):
            created.stage(self.opened)
        self.assertFalse(self.entry.dirty)
        self.assertEqual(len(self.opened), 2)

    def test_proposals_outside_what_was_attached_cannot_be_staged(self):
        (self.root/"foreign.py").write_text(FUNCTION)
        (self.root/"Group").mkdir()
        outside, hidden, inside = "outside what was attached", "visible name", "inside the post-processor library"
        for changes, message in (
                ({"Book/../other.py": FUNCTION}, "not a file this request can add"),
                ({"/tmp/name.md": "text"}, inside), ({"../escape.md": "text"}, inside), ({"": "text"}, inside),
                ({"foreign.py": FUNCTION}, outside), ({"loose.py": FUNCTION}, outside),
                ({"main.graph.py": graph()}, outside), ({"Group/New/main.graph.py": graph()}, outside),
                ({"Book/.hidden.md": "text"}, hidden), ({".Hidden/main.graph.py": graph()}, hidden),
                ({"none/main.graph.py": graph()}, hidden),
                (self.diary | {"Diary/a\nb.md": "text"}, hidden),
                ({"Book/data.json": "{}"}, "not a file"), ({"Book/empty.md": ""}, "not a file"),
                ({"Book/nested/deep.md": "text"}, outside), (self.diary | {"Diary/more/deep.md": "text"}, outside),
                ({"Mail/name.md": "Other"}, "Mail exists but is not attached"),
                ({"Mail/more.md": "text"}, "Mail exists but is not attached"),
                ({"Mail/main.graph.py": graph("sign.py")}, "Mail exists but is not attached"),
                ({"Group/main.graph.py": graph()}, "Group exists but is not attached"),
                ({"Diary/stamp.py": FUNCTION}, "Diary needs a main.graph.py"),
                ({"Diary/main.graph.py": graph("stamp.py")}, "The link to stamp.py has no file")):
            self.refuse(self.context, changes, message)
        self.refuse(self.collect(self.edit.path), self.generation, "Book/main.graph.py exists but is not attached")
        self.refuse(self.collect(self.root/"foreign.py"), {"main.graph.py": graph()}, outside)

    def test_a_reply_with_broken_python_or_links_cannot_be_staged(self):
        main, source = "Book/main.graph.py", graph("edit.py")
        heading = self.generation["Book/heading.py"]
        for changes, message in (
                ({main: FUNCTION}, "Book/main.graph.py · This is a Python function"),
                ({main: source.partition("\n")[2]}, "shebang"),
                ({main: source.removesuffix(syntax.FOOTER)}, "main guard"),
                ({main: self.generation[main]}, "The link to heading.py has no file"),
                ({main: graph("edit.py", "main.graph.py")}, "Recursive"),
                ({main: graph("../../outside.py")}, "inside the post-processor library"),
                ({"Book/edit.py": "def process("}, "Book/edit.py, line 1"),
                ({"Book/edit.py": "value = 1\n"}, "process"),
                ({"Book/helper.py": "value = 1\n"}, "process"),
                ({"Book/second.py": source}, "main.graph.py of its own folder"),
                ({"Book/edit.py": source}, "main.graph.py of its own folder"),
                ({"Book/edit.py": heading}, "Book/edit.py · The link to header.md has no file"),
                ({"Book/edit.py": heading.replace("header", ".secret")}, "visible name"),
                ({"Diary/main.graph.py": FUNCTION, "Diary/stamp.py": FUNCTION}, "Diary/main.graph.py · ")):
            self.refuse(self.context, changes, message)
        for reply in ('{"summary":"a","files":{},"files":{}}', answer({"Book/header.md": None}),
                      '{"files":[],"summary":"Hi"}', "Just some words"):
            with self.assertRaises(ValueError):
                author.parse(self.context, reply)
        question = author.parse(self.context, answer({}, "It trims spaces."))
        self.assertEqual((question.summary, question.changes, question.created), ("It trims spaces.", {}, ()))

    def test_one_attached_file_can_change_and_gain_a_linked_prompt_without_running(self):
        context = self.collect(self.edit.path)
        self.assertEqual(list(context.files), [self.edit.path])
        sentinel = self.book/"untouched"
        code = (f"from pathlib import Path\nPath({str(sentinel)!r}).touch()\nfrom gruve.post import prompt\n"
                'def process(v) -> Transcript: return v.with_text(prompt("tone.md") + v.text)\n')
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
        (self.root/".chain").mkdir()
        with self.assertRaisesRegex(ValueError, "no longer in the library"):
            author.collect(self.root, [self.root/"Gone"], {})
        for targets in ([self.root], [self.root.parent], [self.root/"Data"/"table.json"], [self.root/".chain"],
                        [self.book/"gone.md"/"x"], [self.book/".."/"Mail"/".."/".."/"x.md"]):
            with self.subTest(targets=targets), self.assertRaises(ValueError):
                author.collect(self.root, targets, {})
        self.assertEqual(author.collect(self.root, [self.root/"Data"], {}).files, {})
        example = studio.open_file(self.root, self.mail/"name.md", readonly=True)
        with self.assertRaisesRegex(ValueError, "writable copy"):
            author.collect(self.root, [self.mail/"name.md"], {example.path: example})
