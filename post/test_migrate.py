"""Converting an earlier library is explicit, complete and reversible until it succeeds."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ..service import reprocess
from ..service.pipeline import Home
from ..shape.filters import library as disk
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
                   "def process(v): return v.with_text(prompt('system-prompt.md') + v.text)\n", 0o644)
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
        self.write("shared.py", "def process(v): return v.map(str.upper)\n")
        self.write("solo.post.py", graph('loud = node("shared.py", said)', "deliver = paste(loud)"), 0o700)
        self.write("Box/main.post.py", graph('line = node("line.post.py", said)', "deliver = paste(line)"), 0o700)
        self.write("Box/line.post.py", graph('mark = node("line.py", said)', returns="mark"))
        self.write("Box/line.py", "def process(v): return v.with_text('· ' + v.text)\n")
        self.write("Box/Deep/main.post.py", graph('loud = node("../../shared.py", said)', "deliver = paste(loud)"), 0o700)
        self.write("Box/notes.post.md", "A file that only looks similar.")
        os.symlink("presets/Box", self.home.active_preset)
        moves = migrate.plan(self.home)
        self.assertEqual([(str(m.source.relative_to(self.root)), str(m.target.relative_to(self.root)), m.joins, m.active)
                          for m in moves],
                         [("solo.post.py", "solo/main.graph.py", False, False),
                          ("Box/line.post.py", "Box/line/main.graph.py", False, False),
                          ("Box/main.post.py", "Box/main.graph.py", False, False),
                          ("Box/Deep/main.post.py", "Box/Deep/main.graph.py", False, False)])
        self.assertFalse(any(m.conflict for m in moves))
        self.assertEqual(migrate.apply(self.home, moves), 3)  # Deep keeps its links.
        self.assertFalse([p for p in self.root.rglob("*.post.py")])
        self.assertTrue((self.root / "Box" / "notes.post.md").is_file())
        self.assertEqual(self.home.preset(), "Box")
        self.assertEqual(self.home.processor_names(), ["Box", "Box/Deep", "solo"])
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
        problems = {m.source.name: m.conflict for m in moves}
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
        self.assertIn("cannot convert", moves[0].describe(self.root))
        with self.assertRaisesRegex(ValueError, "Nothing was changed"):
            migrate.apply(self.home, moves)
        self.assertEqual(before, self.tree())
        self.assertEqual(self.home.preset(), "cleanup-openai-luna.post.py")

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
        self.write("shared.py", "def process(v): return v\n")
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
        self.assertIn("No graphs", shown.call_args.args[0])
