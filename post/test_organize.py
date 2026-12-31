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
from .files import ENTRY, identity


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
        """A graph whose function and prompt still lie loose beside its folder."""
        graph = self.root / "Violet" / ENTRY
        node = self.root / "clean.py"
        prompt = self.root / "instructions.md"
        node.write_text("from gruve.post import prompt\n"
                        "def process(v) -> Transcript: return v.with_text(prompt('instructions.md') + v.text)\n")
        prompt.write_text("Entry · ")
        base = studio.syntax.read(studio.initial())
        diagram, _ = studio.insert(base.diagram, "../clean.py", "said")
        library.save(self.home, graph, base.write(diagram), None)
        self.home.select_preset("Violet")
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

    async def test_move_the_parts_the_folder_and_then_the_graph_itself(self):
        graph, node, prompt = self.old_graph()
        folder = graph.parent
        await self.check_selection(graph)
        library.move_many(self.home, self.moves((node, folder/node.name), (prompt, folder/prompt.name)))
        self.assertNotIn("../clean.py", graph.read_text())
        await self.check_selection(graph)
        group = library.mkdir(self.home, self.root, "Notes")
        library.move(self.home, folder, group/"Violet", self.stamp(folder))
        self.assertEqual(self.home.preset(), "Notes/Violet")
        await self.check_selection(group/"Violet"/ENTRY)
        desk = library.mkdir(self.home, self.root, "Desk")
        library.move(self.home, group/"Violet"/ENTRY, desk/ENTRY, self.stamp(group/"Violet"/ENTRY))
        self.assertIn("../Notes/Violet/clean.py", (desk/ENTRY).read_text())
        self.assertEqual(self.home.preset(), "Desk")
        await self.check_selection(desk/ENTRY)
        self.assertNotIn("Notes/Violet", self.home.processor_names())

    async def test_move_the_three_files_including_active_entry_at_once(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Desk")
        batch = self.moves(*((p, folder/p.name) for p in [graph, node, prompt]))
        self.assertEqual(library.move_many(self.home, batch), 1)
        self.assertNotIn("../clean.py", (folder/ENTRY).read_text())
        await self.check_selection(folder/ENTRY)
        self.assertTrue(os.access(folder/ENTRY, os.X_OK))

    async def test_selection_follows_a_renamed_folder_and_a_graph_keeps_its_name(self):
        graph, node, prompt = self.old_graph()
        other = self.root/"Work"
        library.move(self.home, graph.parent, other, self.stamp(graph.parent))
        self.assertEqual(self.home.preset(), "Work")
        await self.check_selection(other/ENTRY)
        self.assertEqual(self.home.resolve().stages[0].name, "Work")
        for target in (other/"blue.py", self.root/ENTRY):
            with self.subTest(target=target), self.assertRaisesRegex(ValueError, ENTRY):
                library.move(self.home, other/ENTRY, target, self.stamp(other/ENTRY))
        inner = library.mkdir(self.home, other, "inner")
        with self.assertRaisesRegex(ValueError, ENTRY):
            library.move(self.home, node, inner/ENTRY, self.stamp(node))
        await self.check_selection(other/ENTRY)

    async def test_a_late_collision_rolls_back_files_links_and_selection(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Notes")
        contents = {p:p.read_bytes() for p in (graph, node, prompt)}
        real_rename = disk.rename
        def fail(old, new, **kwargs):
            if new == folder / prompt.name:
                raise PermissionError
            return real_rename(old, new, **kwargs)
        batch = self.moves((graph, folder/ENTRY), (prompt, folder/prompt.name))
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
            library.move_many(self.home, self.moves((graph, folder/ENTRY), (node, duplicate)))
        batch = self.moves((graph, folder/ENTRY), (prompt, folder/prompt.name))
        prompt.write_text("updated")
        with self.assertRaisesRegex(ValueError, "changed"):
            library.move_many(self.home, batch)
        with self.assertRaises(ValueError):
            library.move(self.home, folder, folder/"child", self.stamp(folder))
        self.assertEqual(duplicate.read_text(), "preserve me")
        self.assertTrue(graph.is_file())

    def test_a_nested_choice_is_a_folder_with_its_own_graph_and_nothing_else(self):
        folder = library.mkdir(self.home, self.root, "Notes")
        helper = folder / "node.py"
        helper.write_text(studio.STARTER)
        helper.chmod(0o700)
        inner = studio.make_processor(self.home, "Inner", folder=folder).path
        self.assertEqual(studio.owner_of(self.root, inner), "Notes/Inner")
        self.assertEqual(choices.review(self.home, "Notes/Inner")["step_info"][0]["name"], "Notes/Inner")
        library.mkdir(self.home, folder, "Plain")
        linked = library.mkdir(self.home, folder, "Linked")
        (linked / ENTRY).symlink_to(inner)
        (self.root / "Alias").symlink_to(folder)
        for bad in ("Notes/node.py", "Notes/../Notes/Inner", "/absolute", "Notes/Inner/" + ENTRY, "Notes/Plain",
                    "Notes/Linked", "Alias/Inner", "Notes//Inner", "Notes/Inner/"):
            with self.subTest(bad=bad), self.assertRaises((ValueError, OSError)):
                choices.review(self.home, bad)
        names = self.home.processor_names()
        self.assertIn("Notes/Inner", names)
        self.assertFalse({"Notes/Linked", "Notes/Plain", "Notes/Inner/" + ENTRY, "Alias/Inner"} & set(names))
        part = studio.make_processor(self.home, "Part", folder=inner.parent).path
        self.assertNotIn("Notes/Inner/Part", self.home.processor_names())
        self.home.select_preset("Notes/Inner/Part")
        self.assertIn("Notes/Inner/Part", self.home.processor_names())
        rows = {r["name"]: r for r in gallery.catalog(self.home, include_graphs=True)}
        self.assertEqual([n for n, r in rows.items() if r["selected"]], ["Notes/Inner/Part"])
        self.assertFalse(rows["Notes/Inner/Part"]["error"])
        self.home.select_preset(None)
        part.chmod(0o600)
        inner.chmod(0o600)
        self.assertNotIn("Notes/Inner", self.home.processor_names())
        self.assertEqual(studio.owner_of(self.root, inner), "")

    async def test_entry_sets_cwd_and_model_template_names_its_prompt(self):
        doc = studio.make_processor(self.home, "Notes", source=studio.NEW_MODEL)
        folder = self.root / "Notes"
        self.assertEqual({p.name for p in folder.iterdir()}, {ENTRY, "edit.py", "system-prompt.md"})
        script = folder / "edit.py"
        self.assertIn('prompt("system-prompt.md")', script.read_text())
        self.assertEqual(choices.review(self.home, doc.owner)["step_info"][0]["providers"], ("OpenAI",))
        library.save(self.home, script, "from pathlib import Path\ndef process(v) -> Transcript:\n"
                     "    Path('counter.txt').write_text(v.text)\n    return v\n", identity(script))
        result = await worker.launch(self.root, doc.path, "one")
        self.assertEqual(result["delivery"], "one")
        self.assertEqual((folder/"counter.txt").read_text(), "one")
        self.assertFalse((self.root/"counter.txt").exists())

    async def test_duplicate_includes_external_prompts_and_shares_no_saved_files(self):
        graph, node, prompt = self.old_graph()
        folder = library.mkdir(self.home, self.root, "Notes")
        library.move(self.home, graph.parent, folder/"Violet", self.stamp(graph.parent))
        copied = studio.duplicate_processor(self.home, self.home.preset(), "Independent")
        self.assertEqual(self.home.preset(), "Notes/Violet")
        prompt.write_text("Different ")
        node.write_text("def process(v) -> Transcript: return None")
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
        self.assertTrue((folder / ENTRY).is_file())
        self.assertFalse(os.access(folder / "10-cleanup.py", os.X_OK))
        plan = choices.review(self.home, name)
        self.assertIn("Anthropic", plan["step_info"][0]["providers"])
        (folder / "system-prompt.md").write_text("Another prompt.")
        self.assertEqual(first, (self.root / "cleanup-haiku" / "system-prompt.md").read_bytes())
        self.assertNotEqual(plan["revision"], choices.review(self.home, name)["revision"])

    async def test_delayed_branch_beats_blanks_and_slow_or_failed_providers(self):
        from . import Transcript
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
                    result = await Runtime(self.root).evaluate(doc.path, Transcript("original"))
                self.assertEqual(result.delivery, expected)
                self.assertEqual(len(result.values), 1)
