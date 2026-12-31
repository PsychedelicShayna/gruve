"""The tree, graph, recorder and worker must agree after a file move."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ..service.pipeline import Home, stage_identity
from ..shape.filters import chain, library, stages
from . import author, studio, syntax, worker
from .files import ENTRY, identity, program
from .library import entries, mkdir, move, save, trash, uses


class Files(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.root = self.home.presets
        self.root.mkdir()
        self.folder = mkdir(self.home, self.root, "Notes")
        self.prompt = self.folder/"system-prompt.md"
        self.script = self.folder/"10-cleanup.py"
        self.graph = self.root/"notes"/ENTRY
        self.local = (
            "#!/usr/bin/env python3\nfrom gruve.shape.filters.cleanup import instructions\n"
            "def transform(text):\n    return '✔ ' + instructions(__file__) + text  # keep\n"
        )
        self.prompt.write_text("word ")
        self.script.write_text(self.local)
        self.script.chmod(0o700)
        self.draft = syntax.create(syntax.read(syntax.create()).diagram.add("../Notes/10-cleanup.py", "said")[0])

    def change(self, old, new):
        stamp = next(entry.stamp for entry in entries(self.root) if entry.path == old)
        return move(self.home, old, new, stamp)

    async def test_trash_leaves_active_referenced_changed_and_nonempty_entries_alone(self):
        def entry(path):
            return next(e for e in entries(self.root) if e.path == path)
        moved = []
        with self.assertRaisesRegex(ValueError, "empty folders"):
            trash(self.home, entry(self.folder), moved.append)
        with self.assertRaisesRegex(ValueError, "uses this file"):
            trash(self.home, entry(self.prompt), moved.append)
        self.home.select_preset("Notes")
        with self.assertRaisesRegex(ValueError, "different post-processor"):
            trash(self.home, entry(self.script), moved.append)
        self.home.select_preset(None)
        old = entry(self.script)
        self.script.write_text(self.local + "# updated\n")
        with self.assertRaisesRegex(ValueError, "changed"):
            trash(self.home, old, moved.append)
        self.assertEqual(moved, [])
        trash(self.home, entry(self.script), moved.append)
        self.assertEqual(moved, [self.script])

    async def test_new_draft_has_no_effect_on_disk(self):
        before = entries(self.root)
        result = await worker.launch(self.root, self.graph, "one", draft=self.draft)
        self.assertEqual(worker.output(result), "✔ word one")
        self.assertEqual(entries(self.root), before)

    async def test_prompt_at_top_level_and_stale_recording(self):
        save(self.home, self.graph, self.draft, None)
        shared = self.root/"system-prompt.md"
        self.assertEqual(self.change(self.prompt, shared), 1)
        self.assertEqual(uses(self.root, shared), (self.script,))
        self.assertEqual(self.script.read_text(), self.local.replace("instructions(__file__)",
                                                                  "instructions(__file__, '../system-prompt.md')"))
        self.assertTrue(os.access(self.script, os.X_OK))
        plan = program(self.root, self.graph)
        old = stage_identity(self.script)
        self.assertEqual(worker.output(await worker.execute(plan, "two")), "✔ word two")
        save(self.home, shared, "number ", identity(shared))
        self.assertNotEqual(old, stage_identity(self.script))
        self.assertNotEqual(plan, program(self.root, self.graph))

    async def test_folder_moves_retarget_only_real_calls_and_keep_selection(self):
        save(self.home, self.graph, self.draft + "# ../Notes/10-cleanup.py\n", None)
        self.home.select_preset(self.folder.name)
        self.assertEqual(self.change(self.folder, self.root/"Daily notes"), 1)
        self.assertEqual(self.home.preset(), "Daily notes")
        self.assertIn("# ../Notes/10-cleanup.py", self.graph.read_text())
        self.assertEqual(worker.output(await worker.execute(program(self.root, self.graph), "three")),
                         "✔ word three")
        self.assertEqual(self.change(self.graph.parent, self.root/"new"), 0)
        self.assertEqual(program(self.root, self.root/"new"/ENTRY).name, "new")

    def test_live_editing_stays_with_the_folder_of_its_graph(self):
        studio.make_processor(self.home, "Journal")
        folder = self.root/"Journal"
        entry = stages.post_entry(folder)
        step = dict(type="luna", mode="apply", repairs=True, context=False)
        chain.save(self.home, "Journal", chain.load(self.home, "Journal")["revision"],
                   [step, dict(type="file", name=entry.name)])
        self.assertEqual(studio.direct_file(self.root, "Journal"), entry)
        # A list is copied with its graph, and a copy of a plain graph has none.
        studio.duplicate_processor(self.home, "Journal", "Copy")
        self.assertEqual(stages.preset_stages(self.root/"Copy")[0], stages.Luna("apply", True, False))
        studio.make_processor(self.home, "Plain")
        self.assertFalse(chain.has_manifest(self.root/studio.duplicate_processor(self.home, "Plain", "Plain two")))
        # Helpers come and go. The graph cannot leave the list behind.
        self.prompt.rename(self.root/"words.md")
        self.change(self.root/"words.md", folder/"words.md")
        self.change(folder/"words.md", self.root/"words.md")
        self.change(self.root/"words.md", folder/"words.md")
        def entry_of(path):
            return next(e for e in entries(self.root) if e.path == path)
        moved = []
        trash(self.home, entry_of(folder/"words.md"), moved.append)
        self.assertEqual(moved, [folder/"words.md"])
        other = mkdir(self.home, self.root, "Other")
        with self.assertRaisesRegex(ValueError, "Turn live editing off"):
            trash(self.home, entry_of(entry), moved.append)
        with self.assertRaisesRegex(ValueError, "Turn live editing off"):
            self.change(entry, other/entry.name)
        self.change(folder, self.root/"Diary")
        self.assertEqual(stages.preset_stages(self.root/"Diary")[0], stages.Luna("apply", True, False))

    def test_no_list_but_luna_may_accompany_a_graph(self):
        """Saving, drafting, moving and removing all accept the same single form."""
        luna, graph = dict(type="luna", mode="apply", repairs=True, context=False), dict(type="file", name=ENTRY)
        text = syntax.create(syntax.read(syntax.create()).diagram.add(origin="said", kind="paste")[0])
        folder = mkdir(self.home, self.root, "Box")
        (folder/"notes.md").write_text("Notes")
        context = author.collect(self.root, (folder,), {})
        for steps in ([], [luna], [graph], [graph, luna], [luna, graph, dict(type="trim")], [luna, luna, graph],
                      [dict(type="trim"), graph], [luna, dict(type="file", name="notes.md")]):
            chain.manifest(folder).write_text(json.dumps(dict(version=1, stages=steps)))
            with self.subTest(steps):
                self.assertFalse(chain.live_graph(folder))
                with self.assertRaises(ValueError):
                    save(self.home, folder/ENTRY, text, None)
                self.assertFalse((folder/ENTRY).exists())
                with self.assertRaisesRegex(ValueError, "already runs"):
                    author._place(context, folder/ENTRY)
                with self.assertRaisesRegex(ValueError, "step list"):
                    self.change(folder, self.folder/"Box")
                with self.assertRaisesRegex(ValueError, "step list"):
                    trash(self.home, next(e for e in entries(self.root) if e.path.name == "notes.md"), self.fail)
        chain.write(chain.manifest(folder), folder, [luna, graph])
        self.assertEqual(author._place(context, folder/ENTRY), folder/ENTRY)
        save(self.home, folder/ENTRY, text, None)
        self.change(folder, self.folder/"Box")
        self.assertEqual(stages.preset_stages(self.folder/"Box", root=self.root)[0], stages.Luna("apply", True, False))
        self.assertIn("Notes/Box", self.home.processor_names())

    def test_a_new_graph_is_saved_with_its_live_editing_or_not_at_all(self):
        luna = dict(type="luna", mode="apply", repairs=True, context=False)
        docs = [studio.from_processor(self.root, "")]
        folder = docs[0].path.parent
        with patch.object(chain, "before_graph", side_effect=ValueError("no")), self.assertRaises(ValueError):
            author.save(self.home, docs, live=luna)
        self.assertFalse(folder.exists())
        self.assertEqual(author.save(self.home, docs, live=luna), (folder,))
        self.assertTrue(chain.live_graph(folder))
        self.assertIsNone(self.home.preset())

    def test_no_lost_edits_links_or_clobbers(self):
        stamp = save(self.home, self.graph, self.draft, None)
        self.graph.write_text("# changed\n")
        with self.assertRaises(ValueError):
            save(self.home, self.graph, self.draft, stamp)
        with self.assertRaises(FileExistsError):
            save(self.home, self.graph, self.draft, None)
        with self.assertRaisesRegex(ValueError, "only executable"):
            save(self.home, self.folder/ENTRY, self.draft.replace("../Notes/", ""), None)
        self.assertFalse(os.path.lexists(self.folder/ENTRY))
        for fresh, text in ((self.root/"fresh"/ENTRY, "def broken(:"), (self.root/ENTRY, self.draft),
                            (self.root/"missing"/"plain.py", self.draft)):
            with self.subTest(fresh=fresh), self.assertRaises(ValueError):
                save(self.home, fresh, text, None)
            self.assertFalse(os.path.lexists(fresh))
            self.assertFalse(os.path.lexists(self.root/"fresh"))
        with self.assertRaises(ValueError):
            save(self.home, self.root.parent/"outside.py", self.draft, None)
        (self.root/"other").symlink_to(self.folder)
        with self.assertRaises(ValueError):
            save(self.home, self.root/"other"/"copy.py", self.draft, None)
        with chain.scripts_in_use(self.home):
            with self.assertRaises(ValueError):
                self.change(self.prompt, self.root/"shared.md")
        self.assertEqual(self.graph.read_text(), "# changed\n")

    def test_move_only_updates_unambiguous_gruve_calls(self):
        shared = self.root / "shared.md"
        other = self.folder / "other.py"
        unrelated = "from tools import prompt\nlabel = prompt('system-prompt.md')\n"
        other.write_text(unrelated)
        custom = self.folder / "private.py"
        shadow = "from gruve.post import prompt\ndef f(prompt): return prompt('system-prompt.md')\n"
        custom.write_text(shadow)
        renamed = self.local.replace("import instructions", "import instructions as read").replace(
            "instructions(__file__)", "read(__file__)")
        self.script.write_text(renamed)
        self.assertEqual(self.change(self.prompt, shared), 1)
        self.assertEqual(custom.read_text(), shadow)
        self.assertEqual(other.read_text(), unrelated)
        self.assertIn("read(__file__, '../shared.md')", self.script.read_text())

    def test_move_rolls_back_all_replacements(self):
        original = library.rename

        def refuse(src, dst, **kw):
            if src == self.prompt:
                raise PermissionError
            original(src, dst, **kw)

        with patch.object(library, "rename", refuse), self.assertRaises(PermissionError):
            self.change(self.prompt, self.root/"shared.md")
        self.assertEqual(self.script.read_text(), self.local)
        self.assertTrue(self.prompt.exists())
        self.assertFalse(list(self.root.rglob(".studio-*")))
