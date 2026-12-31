"""Converting an earlier library is explicit, complete and reversible until it succeeds."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ..service import reprocess
from ..service.pipeline import Home
from ..shape.filters import chain, library as disk, stages
from . import migrate
from .files import ENTRY
from .syntax import FOOTER, HEADER


def graph(*lines, returns=""):
    return HEADER + "said = source()\n" + "".join(line + "\n" for line in lines) + f"process = graph({returns})\n" + FOOTER


class Migration(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        self.root = self.home.presets
        self.root.mkdir()

    def write(self, name, text, mode=0o600):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        path.chmod(mode)
        return path

    def tree(self):
        found = {str(p.relative_to(self.home.root)): (p.lstat().st_mode, p.read_bytes() if p.is_file() else None)
                 for p in self.root.rglob("*")}
        link = self.home.active_preset
        return found, os.readlink(link) if link.is_symlink() else None

    async def run_processor(self, name, text):
        return (await reprocess.process(self.home, reprocess.inspect(self.home, name), text))[0]

    def owner_library(self):
        """The one graph on the owner's machine: beside the folder that holds its function and prompt."""
        old = self.write("cleanup-openai-luna.post.py", graph(
            'clean = node("cleanup-openai-luna/cleanup-openai-luna.py", said)', "deliver = paste(clean)"), 0o755)
        self.write("cleanup-openai-luna/cleanup-openai-luna.py", "from gruve.post import prompt\n"
                   "def process(v) -> Transcript: return v.with_text(prompt('system-prompt.md') + v.text)\n", 0o644)
        self.write("cleanup-openai-luna/system-prompt.md", "Luna · ", 0o644)
        os.symlink("presets/cleanup-openai-luna.post.py", self.home.active_preset)
        return old

    async def test_owner_graph_joins_the_folder_of_its_function_and_stays_selected(self):
        old = self.owner_library()
        before = self.tree()
        moves = migrate.plan(self.home)
        self.assertEqual(before, self.tree())
        folder = self.root / "cleanup-openai-luna"
        move, = moves
        self.assertEqual((move.source, move.target, move.joins, move.active, move.conflict),
                         (old, folder / ENTRY, True, True, ""))
        self.assertEqual(str(move), move.describe(self.root))
        self.assertEqual(move.describe(self.root), "cleanup-openai-luna.post.py → cleanup-openai-luna/main.graph.py"
                         " · into the existing folder, stays selected for dictation")
        self.assertEqual(migrate.apply(self.home, moves), 1)
        self.assertEqual({p.name for p in self.root.iterdir()}, {"cleanup-openai-luna"})
        self.assertEqual({p.name for p in folder.iterdir()}, {ENTRY, "cleanup-openai-luna.py", "system-prompt.md"})
        self.assertIn('node("cleanup-openai-luna.py", said)'.replace('"', "'"), (folder / ENTRY).read_text())
        self.assertTrue(os.access(folder / ENTRY, os.X_OK))
        self.assertFalse(os.access(folder / "cleanup-openai-luna.py", os.X_OK))
        self.assertEqual(self.home.preset(), "cleanup-openai-luna")
        self.assertEqual(self.home.processor_names(), ["cleanup-openai-luna"])
        self.assertEqual(self.home.resolve().stages[0].file, folder / ENTRY)
        self.assertEqual(await self.run_processor("cleanup-openai-luna", "words"), "Luna · words")
        self.assertEqual(migrate.plan(self.home), [])
        self.assertEqual(migrate.apply(self.home, []), 0)

    async def test_every_earlier_shape_is_converted_with_the_links_between_them(self):
        self.write("shared.py", "def process(v) -> Transcript: return v.map(str.upper)\n")
        self.write("solo.post.py", graph('loud = node("shared.py", said)', "deliver = paste(loud)"), 0o700)
        self.write("Box/main.post.py", graph('line = node("line.post.py", said)', "deliver = paste(line)"), 0o700)
        self.write("Box/line.post.py", graph('mark = node("line.py", said)', returns="mark"))
        self.write("Box/line.py", "def process(v) -> Transcript: return v.with_text('· ' + v.text)\n")
        self.write("Box/Deep/main.post.py", graph('loud = node("../../shared.py", said)', "deliver = paste(loud)"), 0o700)
        self.write("Box/notes.post.md", "A file that only looks similar.")
        os.symlink("presets/Box", self.home.active_preset)
        moves = migrate.plan(self.home)
        self.assertEqual([(str(m.source.relative_to(self.root)), str(m.target.relative_to(self.root)), m.joins, m.active)
                          for m in moves],
                         [("solo.post.py", "solo/main.graph.py", False, False),
                          ("Box/line.post.py", "Box/line/main.graph.py", False, False),
                          ("Box/main.post.py", "Box/main.graph.py", False, False),
                          ("Box/Deep/main.post.py", "Box/Deep/main.graph.py", False, False),
                          ("shared.py", "unsorted/shared.py", False, False)])
        self.assertEqual(moves[-1].kind, "shared")
        self.assertFalse(any(m.conflict for m in moves))
        self.assertEqual(migrate.apply(self.home, moves), 4)
        self.assertFalse([p for p in self.root.rglob("*.post.py")])
        self.assertTrue((self.root / "Box" / "notes.post.md").is_file())
        self.assertEqual(self.home.preset(), "Box")
        self.assertEqual(self.home.processor_names(), ["Box", "solo"])  # Deep is a part of Box.
        self.assertFalse(os.access(self.root / "Box" / "line" / ENTRY, os.X_OK))
        self.assertEqual(await self.run_processor("Box", "one"), "· one")
        self.assertEqual(await self.run_processor("solo", "one"), "ONE")
        self.assertEqual(await self.run_processor("Box/Deep", "one"), "ONE")
        self.assertEqual(migrate.plan(self.home), [])

    def test_a_nested_selection_follows_its_graph(self):
        self.write("Notes/Violet.post.py", graph("deliver = paste(said)"), 0o700)
        os.symlink("presets/Notes/Violet.post.py", self.home.active_preset)
        moves = migrate.plan(self.home)
        self.assertTrue(moves[0].active)
        migrate.apply(self.home, moves)
        self.assertEqual(self.home.preset(), "Notes/Violet")
        self.assertEqual(os.readlink(self.home.active_preset), "presets/Notes/Violet")

    def test_conflicts_are_named_and_block_the_whole_plan(self):
        self.owner_library()
        body = graph("deliver = paste(said)")
        self.write("scripts.post.py", graph('a = node("scripts/10-first.py", said)'), 0o700)
        self.write("scripts/10-first.py", "#!/usr/bin/env python3\ndef transform(text): return text\n", 0o700)
        self.write("taken.post.py", body, 0o700)
        self.write("taken/main.graph.py", body, 0o700)
        self.write("other.post.py", body, 0o700)
        self.write("other/diary.txt", "Unrelated")
        self.write("twice.post.py", body, 0o700)
        self.write("twice/main.post.py", body, 0o700)
        self.write("listed.post.py", body, 0o700)
        self.write("listed/.chain.json", '{"version": 1, "stages": []}')
        (self.root / "file").write_text("x")
        self.write("file.post.py", body, 0o700)
        (self.root / "alias").symlink_to(self.root / "other")
        self.write("alias.post.py", body, 0o700)
        linked = self.write("linked.post.py", body, 0o700)
        os.link(linked, self.root / "second-name.py")
        before = self.tree()
        moves = migrate.plan(self.home)
        problems = {m.source.name: m.conflict for m in moves if m.kind == "graph"}
        self.assertEqual(problems.pop("cleanup-openai-luna.post.py"), "")
        self.assertEqual(set(problems), {"scripts.post.py", "taken.post.py", "other.post.py", "twice.post.py",
                                         "main.post.py", "listed.post.py", "file.post.py", "alias.post.py",
                                         "linked.post.py"})
        for name, reason in [("scripts.post.py", "executable 10-first.py"), ("taken.post.py", "already exists"),
                             ("other.post.py", "uses nothing in it"), ("twice.post.py", "uses nothing in it"),
                             ("main.post.py", "another file"), ("listed.post.py", "step list"),
                             ("file.post.py", "not a folder"), ("alias.post.py", "not a folder"),
                             ("linked.post.py", "hard link")]:
            with self.subTest(name=name):
                self.assertIn(reason, problems[name])
        self.assertIn("cannot convert", next(str(m) for m in moves if m.conflict))
        with self.assertRaisesRegex(ValueError, "Nothing was changed"):
            migrate.apply(self.home, moves)
        self.assertEqual(before, self.tree())
        self.assertEqual(self.home.preset(), "cleanup-openai-luna.post.py")

    def luna_list(self, name, *extra, mode="apply"):
        """A step list of the earlier format: Luna and then what is named here."""
        steps = [dict(type="luna", mode=mode, repairs=True, context=False), *extra]
        return self.write(name, json.dumps(dict(version=1, stages=steps)))

    def test_live_editing_stays_before_its_graph(self):
        body = graph("deliver = paste(said)")
        self.write("solo.post.py", body, 0o700)
        self.luna_list(".solo.post.py.chain.json", dict(type="file", name="self"))
        self.write("Box/main.post.py", body, 0o700)
        self.luna_list("Box/.chain.json", dict(type="file", name="main.post.py"), mode="preview")
        self.write("Box/line.post.py", graph(returns="said"))
        before, moves = self.tree(), migrate.plan(self.home)
        self.assertEqual([m.conflict for m in moves], ["", "", ""])
        real = disk.rename

        def fail(old, new, **kwargs):
            if new == self.root / "solo" / ".chain.json":
                raise PermissionError
            return real(old, new, **kwargs)
        with patch.object(disk, "rename", fail), self.assertRaises(PermissionError):
            migrate.apply(self.home, moves)
        self.assertEqual(before, self.tree())
        migrate.apply(self.home, migrate.plan(self.home))
        for name, mode in (("solo", "apply"), ("Box", "preview")):
            luna, program = stages.preset_stages(self.root / name, root=self.root)
            self.assertEqual((luna, program.file), (stages.Luna(mode, True, False), self.root / name / ENTRY))
        self.assertFalse(chain.has_manifest(self.root / "Box" / "line"))
        self.assertEqual({p.name for p in self.root.iterdir()}, {"solo", "Box"})
        self.assertEqual(migrate.plan(self.home), [])

    def test_any_other_step_list_beside_a_graph_is_a_conflict(self):
        body, itself = graph("deliver = paste(said)"), dict(type="file", name="main.post.py")
        self.write("Box/main.post.py", body, 0o700)
        self.write("solo.post.py", body, 0o700)
        for steps in ([], [dict(type="trim")], [itself, dict(type="trim")], [dict(type="file", name=ENTRY)]):
            with self.subTest(steps):
                self.luna_list("Box/.chain.json", *steps)
                self.luna_list(".solo.post.py.chain.json", *(dict(s, name="self") if "name" in s else s for s in steps),
                               *[dict(type="trim")] * (len(steps) == 1))
                self.assertTrue(all("step list" in m.conflict for m in migrate.plan(self.home)))
        self.write("Box/.chain.json", json.dumps(dict(version=1, stages=[itself])))  # Without Luna it has no purpose.
        self.assertIn("step list", migrate.plan(self.home)[0].conflict)

    def owner_loose_files(self):
        """The rest of the owner's library, beside the graph from owner_library()."""
        self.write("10-cleanup-copy.py", "#!/usr/bin/env python3\nimport sys\nfrom pathlib import Path\n"
                   "sys.stdout.write(Path(__file__).with_suffix('.md').read_text() + sys.stdin.read())\n", 0o755)
        self.write("10-cleanup-copy.md", "Copy · ", 0o644)
        self.write("cleaner-system-prompt.md", "Nothing reads this.", 0o644)
        self.write("haiku.py", "def process(value) -> Transcript:\n    return value\n", 0o644)
        self.write("cleanup-codex/10-cleanup.py", "#!/usr/bin/env python3\nimport sys\n"
                   "sys.stdout.write(sys.stdin.read().upper())\n", 0o755)
        self.write("cleanup-codex/system-prompt.md", "Codex", 0o644)
        (self.root / "cleanup-test").mkdir()
        self.write(".trash/old.post.py", graph("deliver = paste(said)"), 0o755)
        self.write(".trash/note.md", "Gone")

    async def test_owner_library_ends_with_only_folders_and_the_same_selection(self):
        from ..shape.filters import gallery
        self.owner_library()
        self.owner_loose_files()
        trash = {p.name: p.read_bytes() for p in (self.root / ".trash").iterdir()}
        moves = migrate.plan(self.home)
        self.assertEqual([m.describe() for m in moves], [
            "cleanup-openai-luna.post.py → cleanup-openai-luna/main.graph.py"
            " · into the existing folder, stays selected for dictation",
            "10-cleanup-copy.py → 10-cleanup-copy/10-cleanup-copy.py · a script gets a folder of its own",
            "10-cleanup-copy.md → 10-cleanup-copy/10-cleanup-copy.md · stays with the script of the same name",
            "cleaner-system-prompt.md → unsorted/cleaner-system-prompt.md · nothing uses it",
            "haiku.py → unsorted/haiku.py · nothing uses it"])
        migrate.apply(self.home, moves)
        self.assertEqual(sorted(p.name for p in self.root.iterdir()),
                         [".trash", "10-cleanup-copy", "cleanup-codex", "cleanup-openai-luna", "cleanup-test", "unsorted"])
        self.assertTrue(all(p.is_dir() and not p.is_symlink() for p in self.root.iterdir()))
        self.assertEqual(trash, {p.name: p.read_bytes() for p in (self.root / ".trash").iterdir()})
        self.assertEqual(self.home.preset(), "cleanup-openai-luna")
        self.assertEqual(self.home.resolve().stages[0].file, self.root / "cleanup-openai-luna" / ENTRY)
        self.assertEqual(await self.run_processor("cleanup-openai-luna", "words"), "Luna · words")
        self.assertEqual(await self.run_processor("10-cleanup-copy", "words"), "Copy · words")
        self.assertEqual(await self.run_processor("cleanup-codex", "words"), "WORDS")
        self.assertTrue(os.access(self.root / "10-cleanup-copy" / "10-cleanup-copy.py", os.X_OK))
        self.assertEqual(self.home.processor_names(), ["10-cleanup-copy", "cleanup-codex", "cleanup-openai-luna"])
        rows = {r["name"]: r for r in gallery.catalog(self.home, include_graphs=True)}
        self.assertEqual([n for n, r in rows.items() if r["selected"]], ["cleanup-openai-luna"])
        self.assertFalse(any(r["error"] for r in rows.values()), rows)
        self.assertEqual(migrate.plan(self.home), [])

    def test_an_active_script_stays_selected_as_its_folder(self):
        self.owner_loose_files()
        os.symlink("presets/10-cleanup-copy.py", self.home.active_preset)
        (self.home.root / ".last-pipeline").write_text("10-cleanup-copy.py")
        moves = migrate.plan(self.home)
        self.assertIn("stays selected for dictation", str(moves[0]))
        migrate.apply(self.home, moves)
        self.assertEqual(self.home.preset(), "10-cleanup-copy")
        self.assertEqual(self.home.resolve().stages, (self.root / "10-cleanup-copy" / "10-cleanup-copy.py",))
        self.assertEqual((self.home.root / ".last-pipeline").read_text(), "10-cleanup-copy")

    def test_a_loose_file_follows_its_only_user_and_later_runs_join_unsorted(self):
        self.write("Box/main.graph.py", graph('a = node("../clean.py", said)', "deliver = paste(a)"), 0o700)
        self.write("clean.py", "from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(prompt('clean.md'))\n")
        self.write("clean.md", "Clean")
        self.write("draft.py", "from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(prompt('draft.md'))\n")
        self.write("draft.md", "Draft")
        self.write("unsorted/earlier.md", "From last time")
        moves = migrate.plan(self.home)
        self.assertEqual({m.source.name: (str(m.target.parent.relative_to(self.root)), m.kind) for m in moves},
                         {"clean.py": ("Box", "used"), "clean.md": ("Box", "used"),
                          "draft.py": ("unsorted", "unsorted"), "draft.md": ("unsorted", "used")})
        migrate.apply(self.home, moves)
        self.assertIn("node('clean.py', said)", (self.root / "Box" / ENTRY).read_text())
        self.assertEqual({p.name for p in (self.root / "unsorted").iterdir()}, {"earlier.md", "draft.py", "draft.md"})
        self.assertEqual(self.home.processor_names(), ["Box"])

    def test_loose_files_that_need_a_decision_are_named(self):
        self.write("tool", "#!/bin/sh\ncat\n", 0o755)
        self.write("pair.py", "#!/bin/sh\ncat\n", 0o755)
        self.write("pair.sh", "#!/bin/sh\ncat\n", 0o755)
        self.write("taken.py", "#!/bin/sh\ncat\n", 0o755)
        self.write("taken/notes.md", "Already here")
        self.write("both.py", "#!/bin/sh\ncat\n", 0o755)
        self.write("both.post.py", graph("deliver = paste(said)"), 0o755)
        self.write("unsorted/10-run.py", "#!/bin/sh\ncat\n", 0o755)
        self.write("stray.md", "Nothing reads this.")
        self.write("listed.py", "#!/bin/sh\ncat\n", 0o755)
        self.write(".listed.py.chain.json", '{"version": 1, "stages": []}')
        (self.root / "alias.py").symlink_to(self.root / "tool")
        before = self.tree()
        problems = {m.source.name: m.conflict for m in migrate.plan(self.home)}
        self.assertNotIn("alias.py", problems)
        for name, reason in [("tool", "no file extension"), ("pair.py", "pair.sh has the same name"),
                             ("pair.sh", "pair.py has the same name"), ("taken.py", "taken already exists"),
                             ("both.py", "would also take the folder both"),
                             ("both.post.py", "would also take the folder both"),
                             ("stray.md", "unsorted is taken"), ("listed.py", "step list")]:
            with self.subTest(name=name):
                self.assertIn(reason, problems[name])
        with self.assertRaisesRegex(ValueError, "Nothing was changed"):
            migrate.apply(self.home, migrate.plan(self.home))
        self.assertEqual(before, self.tree())

    def test_the_remembered_choice_and_the_canvas_layout_follow_a_graph(self):
        import hashlib
        old = self.owner_library()
        os.unlink(self.home.active_preset)
        (self.home.root / ".last-pipeline").write_text("cleanup-openai-luna.post.py\n")
        layouts = self.home.root / "state" / "studio-layouts"
        layouts.mkdir(parents=True)

        def key(path):
            return layouts / (hashlib.sha256(str(path).encode()).hexdigest()[:32] + ".json")
        key(old).write_text('{"clean": [40, 80]}')
        migrate.apply(self.home, migrate.plan(self.home), layouts=layouts)
        new = self.root / "cleanup-openai-luna" / ENTRY
        self.assertEqual([p.read_text() for p in layouts.iterdir()], ['{"clean": [40, 80]}'])
        self.assertTrue(key(new).is_file())
        self.assertEqual((self.home.root / ".last-pipeline").read_text(), "cleanup-openai-luna")
        self.assertIsNone(self.home.preset())

    def test_a_plan_made_before_another_change_is_refused(self):
        old = self.owner_library()
        moves = migrate.plan(self.home)
        old.write_text(old.read_text() + "# edited since\n")
        before = self.tree()
        with self.assertRaisesRegex(ValueError, "changed since"):
            migrate.apply(self.home, moves)
        self.assertEqual(before, self.tree())

    def test_a_failure_part_way_restores_files_links_folders_and_selection(self):
        self.owner_library()
        self.write("shared.py", "def process(v) -> Transcript: return v\n")
        self.write("solo.post.py", graph('same = node("shared.py", said)'), 0o700)
        self.write("zebra.post.py", graph('same = node("shared.py", said)'), 0o700)
        before = self.tree()
        moves = migrate.plan(self.home)
        real = disk.rename

        def fail(old, new, **kwargs):
            if new == self.root / "zebra" / ENTRY:
                raise PermissionError
            return real(old, new, **kwargs)
        with patch.object(disk, "rename", fail), self.assertRaises(PermissionError):
            migrate.apply(self.home, moves)
        self.assertEqual(before, self.tree())
        self.assertFalse(list(self.root.rglob(".studio-*")))
        with self.assertRaisesRegex(ValueError, "changed since"):
            migrate.apply(self.home, moves)  # Restoring a file gives it a new change time.
        self.assertEqual(migrate.apply(self.home, migrate.plan(self.home)), 3)
        self.assertEqual(self.home.preset(), "cleanup-openai-luna")

    def test_command_shows_the_plan_and_converts_only_with_apply(self):
        from ..service import __main__ as cli
        self.owner_library()
        before = self.tree()
        arguments = ["gruve", "--config", str(self.home.root / "config.toml"), "migrate-graphs"]
        with patch("sys.argv", arguments), patch("builtins.print") as shown:
            self.assertEqual(cli.main(), 0)
        self.assertIn("cleanup-openai-luna/main.graph.py", shown.call_args_list[0].args[0])
        self.assertIn("Nothing was changed", shown.call_args_list[-1].args[0])
        self.assertEqual(before, self.tree())
        with patch("sys.argv", [*arguments, "--apply"]), patch("builtins.print"):
            self.assertEqual(cli.main(), 0)
        self.assertEqual(self.home.preset(), "cleanup-openai-luna")
        with patch("sys.argv", [*arguments, "--apply"]), patch("builtins.print") as shown:
            self.assertEqual(cli.main(), 0)
        self.assertIn("already a folder", shown.call_args.args[0])
