"""Test the complete path from a Studio file operation to a held dictation result."""
from pathlib import Path
import asyncio
import os
import tempfile
import unittest
from unittest.mock import patch

from ..service import choices, reprocess
from ..service.pipeline import Home
from ..shape.filters import gallery, library as disk
from . import library, studio, worker
from .files import identity


class Projects(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.home.ensure()
        self.root = self.home.presets

    def stamp(self, p):
        return next(e.stamp for e in library.entries(self.root) if e.path == p)

    def moves(self, *pairs):
        return [(p, q, self.stamp(p)) for p, q in pairs]

    def old_graph(self):
        graph = self.root / "Violet.post.py"
        node = self.root / "clean.py"
        prompt = self.root / "instructions.md"
        node.write_text("from gruve.post import prompt\n"
                        "def process(v): return v.with_text(prompt('instructions.md') + v.text)\n")
        prompt.write_text("Entry · ")
        base = studio.syntax.read(studio.initial())
        diagram, _ = studio.insert(base.diagram, "clean.py", "said")
        library.save(self.home, graph, base.write(diagram), None)
        self.home.select_preset(graph.name)
        return graph, node, prompt

    async def check_selection(self, entry):
        name = studio.owner_of(self.root, entry)
        self.assertEqual(self.home.preset(), name)
        self.assertIn(name, self.home.processor_names())
        self.assertEqual(studio.direct_file(self.root, name), entry)
        self.assertEqual(self.home.resolve().stages[0].file, entry)
        self.assertEqual(choices.review(self.home, name)["step_info"][0]["kind"], "graph")
        rows = gallery.catalog(self.home, include_graphs=True)
        row = next(r for r in rows if r["name"] == name)
        self.assertFalse(row["error"])
        self.assertEqual(row["step_info"][0]["kind"], "graph")
        plan = reprocess.inspect(self.home, name)
        result, *_ = await reprocess.process(self.home, plan, "violet")
        self.assertEqual(result, "Entry · violet")
        self.assertEqual(self.home.preset(), name)

    async def test_move_active_entry_and_its_parts_both_together_and_one_at_a_time(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Violet")
        nested = folder / graph.name
        library.move(self.home, graph, nested, self.stamp(graph))
        self.assertIn("../clean.py", nested.read_text())
        await self.check_selection(nested)
        self.assertNotIn("Violet", self.home.processor_names())
        library.move_many(self.home, self.moves((node, folder/node.name), (prompt, folder/prompt.name)))
        self.assertNotIn("../clean.py", nested.read_text())
        await self.check_selection(nested)
        group = library.mkdir(self.home, self.root, "Notes")
        library.move(self.home, folder, group/"Violet", self.stamp(folder))
        await self.check_selection(group/"Violet"/graph.name)

    async def test_move_the_three_files_including_active_entry_at_once(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Desk")
        batch = self.moves(*((p, folder/p.name) for p in [graph, node, prompt]))
        self.assertEqual(library.move_many(self.home, batch), 0)
        await self.check_selection(folder/graph.name)
        self.assertTrue(os.access(folder/graph.name, os.X_OK))

    async def test_main_entry_follows_a_rename_and_the_move_of_its_folder(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Local")
        main = folder/"main.post.py"
        library.move(self.home, graph, main, self.stamp(graph))
        self.assertEqual(self.home.preset(), "Local")
        await self.check_selection(main)
        self.assertNotIn("Local/main.post.py", self.home.processor_names())
        other = self.root/"Work"
        library.move(self.home, folder, other, self.stamp(folder))
        await self.check_selection(other/main.name)
        library.move(self.home, other/main.name, other/"blue.post.py", self.stamp(other/main.name))
        await self.check_selection(other/"blue.post.py")

    async def test_a_late_collision_rolls_back_files_links_and_selection(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Notes")
        contents = {p:p.read_bytes() for p in (graph, node, prompt)}
        real_rename = disk.rename
        def fail(old, new, **kwargs):
            if new == folder / prompt.name:
                raise PermissionError
            return real_rename(old, new, **kwargs)
        batch = self.moves((graph, folder/graph.name), (prompt, folder/prompt.name))
        with patch.object(disk, "rename", fail), self.assertRaises(PermissionError):
            library.move_many(self.home, batch)
        self.assertEqual(contents, {p:p.read_bytes() for p in contents})
        self.assertFalse(list(folder.iterdir()))
        self.assertFalse(list(self.root.rglob(".studio-*")))
        await self.check_selection(graph)

    def test_preflight_rejects_collision_staleness_and_moving_into_a_descendant(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Notes")
        duplicate = folder / node.name
        duplicate.write_text("preserve me")
        with self.assertRaises(FileExistsError):
            library.move_many(self.home, self.moves((graph, folder/graph.name), (node, duplicate)))
        batch = self.moves((graph, folder/graph.name), (prompt, folder/prompt.name))
        prompt.write_text("updated")
        with self.assertRaisesRegex(ValueError, "changed"):
            library.move_many(self.home, batch)
        with self.assertRaises(ValueError):
            library.move(self.home, folder, folder/"child", self.stamp(folder))
        self.assertEqual(duplicate.read_text(), "preserve me")
        self.assertTrue(graph.is_file())

    def test_only_explicit_nested_entries_are_selectable(self):
        folder = library.mkdir(self.home, self.root, "Notes")
        helper = folder / "node.py"
        helper.write_text(studio.STARTER)
        helper.chmod(0o700)
        (folder / "nested.post.py").symlink_to(helper)
        (self.root / "Alias").symlink_to(folder)
        for bad in ("Notes/node.py", "Notes/../rename.post.py", "/absolute.post.py",
                    "Notes/nested.post.py", "Alias/nested.post.py", "Notes//bad.post.py"):
            with self.subTest(bad=bad), self.assertRaises((ValueError, OSError)):
                choices.review(self.home, bad)
        self.assertNotIn("Notes/nested.post.py", self.home.processor_names())

    async def test_entry_sets_cwd_and_model_template_names_its_prompt(self):
        doc = studio.make_processor(self.home, "Notes", source=studio.NEW_MODEL)
        folder = self.root / "Notes"
        self.assertEqual({p.name for p in folder.iterdir()}, {"main.post.py", "edit.py", "system-prompt.md"})
        script = folder / "edit.py"
        self.assertIn('prompt("system-prompt.md")', script.read_text())
        self.assertEqual(choices.review(self.home, doc.owner)["step_info"][0]["providers"], ("OpenAI",))
        library.save(self.home, script, "from pathlib import Path\ndef process(v):\n"
                     "    Path('counter.txt').write_text(v.text)\n    return v\n", identity(script))
        result = await worker.launch(self.root, doc.path, "one")
        self.assertEqual(result["delivery"], "one")
        self.assertEqual((folder/"counter.txt").read_text(), "one")
        self.assertFalse((self.root/"counter.txt").exists())

    async def test_duplicate_includes_external_prompts_and_shares_no_saved_files(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Notes")
        library.move(self.home, graph, folder/graph.name, self.stamp(graph))
        copied = studio.duplicate_processor(self.home, self.home.preset(), "Independent")
        self.assertEqual(self.home.preset(), "Notes/Violet.post.py")
        prompt.write_text("Different ")
        node.write_text("def process(v): return None")
        plan = reprocess.inspect(self.home, copied)
        self.assertEqual((await reprocess.process(self.home, plan, "blue"))[0], "Entry · blue")
        self.assertTrue((self.root/"Independent"/"shared"/"instructions.md").is_file())

    def test_older_cleanup_duplicate_makes_its_prompt_and_model_obvious(self):
        self.home.select_preset("cleanup-haiku")
        name = studio.duplicate_processor(self.home, "cleanup-haiku", "My cleanup")
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        folder = self.root / name
        first = (self.root / "cleanup-haiku" / "system-prompt.md").read_bytes()
        self.assertEqual(first, (folder / "system-prompt.md").read_bytes())
        self.assertIn("instructions(__file__, 'system-prompt.md')", (folder/"10-cleanup.py").read_text())
        self.assertTrue((folder / "main.post.py").is_file())
        self.assertFalse(os.access(folder / "10-cleanup.py", os.X_OK))
        plan = choices.review(self.home, name)
        self.assertIn("Anthropic", plan["step_info"][0]["providers"])
        (folder / "system-prompt.md").write_text("Another prompt.")
        self.assertEqual(first, (self.root / "cleanup-haiku" / "system-prompt.md").read_bytes())
        self.assertNotEqual(plan["revision"], choices.review(self.home, name)["revision"])

    async def test_delayed_branch_beats_blanks_and_slow_or_failed_providers(self):
        from . import Value
        from .runtime import Runtime
        doc = studio.make_processor(self.home, "Voices", race=True, fallback=.05)
        for early, expected in [("edited", "edited"), ("   ", "original"), (None, "original")]:
            async def fake(model, *args, **kwargs):
                if model.provider == "anthropic":
                    await asyncio.Event().wait()
                if early is None:
                    raise TimeoutError
                return early
            with patch("gruve.post.ask", fake):
                async with asyncio.timeout(2):
                    result = await Runtime(self.root).evaluate(doc.path, Value("original"))
                self.assertEqual(result.delivery, expected)
                self.assertEqual(len(result.values), 1)
