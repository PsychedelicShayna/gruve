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
from ..shape.filters import source_files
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
        self.assertEqual([call.args[0] for call in shown.call_args_list],
                         ["Every post-processor is already a folder.", "No file uses the earlier names."])


OPUS = '''"""Opus cleanup. Edit system-prompt.md in this folder to change its instructions."""
from gruve.post import Model, Value, ask, prompt
from gruve.shape.filters.prelude import unwrap_transcript


async def process(value: Value) -> Value:
    model = Model("anthropic", "claude-opus-5-5")
    instructions = prompt('system-prompt.md')
    words = (value.text or "").strip()   # naïve — kept

    transcript = f"<transcript>\\n{words}\\n</transcript>"
    reply = await ask(model, transcript, instructions=instructions)
    return value.with_text(unwrap_transcript(reply))
'''
CLEAN = '''#!/usr/bin/python3 -PS
"""Haiku on the Anthropic API. Edit system-prompt.md beside this file to change cleanup."""

import os
from gruve.shape.filters.cleanup import clean, instructions, run


def transform(text: str) -> str:
    return clean(text, prompt=instructions(__file__), provider='anthropic', model='claude-haiku-5-5',
                 effort=os.getenv('CLEANUP_EFFORT', 'low'), thinking=os.getenv('CLEANUP_THINKING', 'disabled'))


if __name__ == '__main__':
    raise SystemExit(run(transform))
'''
COPY = '''#!/usr/bin/python3 -PS
from pathlib import Path
from gruve.shape.filters.cleanup import clean, run


def transform(text: str) -> str:
    return clean(text, prompt=Path(__file__).with_suffix('.md').read_text(encoding='utf-8'), provider='openai', model='gpt-6-luna',
                 effort='low', tier='priority')


if __name__ == '__main__':
    raise SystemExit(run(transform))
'''


# The cleaner that earlier versions supplied for xAI, as it was.
PROGRAM = r'''#!/usr/bin/env python3
"""Dictation cleanup through a language model. stdin: transcript. stdout: cleaned text.

Clone this preset directory and edit the settings below. The system prompt is
system-prompt.md beside this file; it is not executable, so the pipeline runner
skips it. Standard library only: no virtual environment or SDK required.
A nonzero exit or empty output makes GRUVE deliver the raw transcript.
"""
import json
import subprocess
import sys
import urllib.request
from pathlib import Path

# ---- settings -------------------------------------------------------------
# 'responses': OpenAI Responses API, streamed (the Codex/ChatGPT endpoint).
# 'chat':      OpenAI-compatible /v1/chat/completions (xAI, OpenRouter, local).
API = 'chat'
URL = 'https://api.x.ai/v1/chat/completions'
MODEL = 'grok-4.20-0309-non-reasoning'
REASONING_EFFORT = None  # Responses API only; None omits it.
# Prints a bearer token. npi owns the OAuth refresh, so ask it every time.
TOKEN_COMMAND = ['npi', 'token', 'xai-oauth']
TIMEOUT = 60
# ---------------------------------------------------------------------------

PROMPT = (Path(__file__).resolve().parent / 'system-prompt.md').read_text()


def token():
    return subprocess.run(TOKEN_COMMAND, capture_output=True, text=True, check=True, timeout=30).stdout.strip()


def post(body, stream):
    request = urllib.request.Request(URL, json.dumps(body).encode(), {
        'Authorization': f'Bearer {token()}',
        'Content-Type': 'application/json',
        'Accept': 'text/event-stream' if stream else 'application/json',
    })
    return urllib.request.urlopen(request, timeout=TIMEOUT)


def responses(transcript):
    body = {'model': MODEL, 'instructions': PROMPT, 'stream': True, 'store': False,
            'input': [{'role': 'user', 'content': [{'type': 'input_text', 'text': transcript}]}]}
    if REASONING_EFFORT:
        body['reasoning'] = {'effort': REASONING_EFFORT}
    text = []
    with post(body, stream=True) as response:
        for line in response:
            if not line.startswith(b'data:'):
                continue
            try:
                event = json.loads(line[5:])
            except ValueError:
                continue
            if event.get('type') == 'response.output_text.delta':
                text.append(event['delta'])
            elif event.get('type') in ('response.failed', 'error'):
                raise RuntimeError(json.dumps(event)[:500])
    return ''.join(text)


def chat(transcript):
    body = {'model': MODEL, 'messages': [{'role': 'system', 'content': PROMPT}, {'role': 'user', 'content': transcript}]}
    with post(body, stream=False) as response:
        return json.load(response)['choices'][0]['message']['content']


def main():
    raw = sys.stdin.read().strip()
    if not raw:
        return 1
    cleaned = (responses if API == 'responses' else chat)(f'<transcript>\n{raw}\n</transcript>').strip()
    cleaned = cleaned.removeprefix('<transcript>').removesuffix('</transcript>').strip()
    if not cleaned:
        return 1
    sys.stdout.write(cleaned)
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
'''


class Code(unittest.IsolatedAsyncioTestCase):
    """Earlier nodes and clean() scripts become the new style. Anything else is left alone with a reason."""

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

    def node(self, body, imports="Model, Value, ask"):
        return f"from gruve.post import {imports}\n\n\nasync def process(value: Value) -> Value:\n{body}"

    def test_an_earlier_node_keeps_its_own_lines_and_gets_the_turns_in_plain_sight(self):
        text, notes = migrate.convert_node(OPUS)
        self.assertEqual(notes, [])
        self.assertEqual(text, OPUS.replace("from gruve.post import Model, Value, ask, prompt",
                                            "from gruve.post import Conversation, Effort, Transcript, endpoints, prompt")
                         .replace("Value", "Transcript").replace('    model = Model("anthropic", "claude-opus-5-5")\n', "")
                         .replace("    reply = await ask(model, transcript, instructions=instructions)\n",
                                  "    chat = Conversation(system=instructions)\n    chat.append_user(transcript)\n"
                                  '    reply = (await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5", effort=Effort.LOW)).text\n'))
        self.assertIsNone(migrate.convert_node(text))  # Converting again changes nothing.

    def test_each_earlier_call_has_its_new_form(self):
        for body, expected in (
                ("    return value.with_text(await ask(LUNA, value.text, instructions=prompt('a.md'), headers=mine))\n",
                 "    return value.with_text((await endpoints.OPENAI_RESPONSES.send(Conversation(system=prompt('a.md')).append_user(value.text), "
                 'model="gpt-6-luna", effort=Effort.LOW, tier=Tier.PRIORITY, headers=mine)).text)\n'),
                ("    reply = await respond(Model('openrouter', 'openai/gpt-6-luna'), value.text, history=turns)\n    return value.with_text(reply.text)\n",
                 "    chat = Conversation(turns=turns)\n    chat.append_user(value.text)\n"
                 '    reply = await endpoints.OPENROUTER_COMPLETIONS.send(chat, model="openai/gpt-6-luna")\n    return value.with_text(reply.text)\n'),
                ("    reply = await ask(Model('openai', 'gpt-6-luna', 'high'), value.text, api='chat/completions')\n    return value.with_text(reply)\n",
                 "    chat = Conversation()\n    chat.append_user(value.text)\n"
                 '    reply = (await endpoints.OPENAI_COMPLETIONS.send(chat, model="gpt-6-luna", effort=Effort.HIGH)).text\n    return value.with_text(reply)\n'),
                ("    scores = await score(JEV, value.text, topic='New topic?', code='Is it code?')\n    return value.with_data(**scores)\n",
                 '    scores = await judges.ask_all(endpoints.OPENROUTER_DECISIONS, {"topic": \'New topic?\', "code": \'Is it code?\'}, '
                 'value.text, model="typesafe/jev-1.16")\n    return value.with_data(**scores)\n'),
                ("    scores = await judge(LUNA_DECISIONS, value.text, questions)\n    return value.with_data(**scores)\n",
                 '    scores = await judges.ask_all(endpoints.OPENAI_DECISIONS, questions, value.text, model="gpt-6-luna")\n'
                 "    return value.with_data(**scores)\n"),
                ("    order = await rank(DecisionModel('openai', 'm'), value.text, topics, rubric='Same topic?')\n    return value.with_data(**order)\n",
                 "    order = {pick.name: pick.score for pick in await judges.rank(endpoints.OPENAI_DECISIONS, topics, value.text, "
                 "rubric='Same topic?', model=\"m\")}\n    return value.with_data(**order)\n")):
            with self.subTest(body=body):
                names = "DecisionModel, HAIKU, JEV, LUNA, LUNA_DECISIONS, Model, Value, ask, judge, prompt, rank, respond, score"
                text, _ = migrate.convert_node(self.node(body, names))
                self.assertIn(expected.replace("Value", "Transcript"), text)
                self.assertNotIn("Model", text.replace("model=", ""))

    def test_a_setting_the_endpoint_does_not_take_is_left_out_and_named(self):
        text, notes = migrate.convert_node(self.node(
            "    m = Model('anthropic', 'claude-haiku-5-5', tier='priority', thinking='adaptive')\n"
            "    return value.with_text(await ask(m, value.text))\n"))
        self.assertIn('model="claude-haiku-5-5", effort=Effort.LOW, thinking=Thinking.ADAPTIVE)', text)
        self.assertEqual(notes, ["tier='priority' is left out, because ANTHROPIC_MESSAGES does not take it"])

    def test_what_cannot_be_read_is_left_alone_with_the_reason(self):
        for body, imports, reason in (
                ("    return value.with_text(await ask(pick(), value.text))\n", "Model, Value, ask", "chosen while it runs"),
                ("    m = Model(os.environ['P'], 'x')\n    return value.with_text(await ask(m, value.text))\n", "Model, Value, ask", "computed"),
                ("    m = Model('openai', 'x')\n    print(m.name)\n    return value.with_text(await ask(m, value.text))\n",
                 "Model, Value, ask", "used for more than a request"),
                ("    return value.to('edit')\n", "Value", "routes with .to"),
                ("    return await request(LUNA, {})\n", "LUNA, Value, request", r"Request\(endpoint, body\).send_raw\(\)"),
                ("    return value.with_text(await ask(Model('mistral', 'x'), value.text))\n", "Model, Value, ask", "no endpoint for the provider 'mistral'"),
                ("    return value.with_text(await ask(LUNA, value.text, temperature=1))\n", "LUNA, Value, ask", "does not know")):
            with self.subTest(body=body), self.assertRaisesRegex(migrate.Unrecognised, reason):
                migrate.convert_node(self.node(body, imports))
        with self.assertRaisesRegex(migrate.Unrecognised, "return type"):
            migrate.convert_node("from gruve.post import Value\ndef process(value: Value):\n    return value\n")
        self.assertIsNone(migrate.convert_node("from gruve.post import Transcript\ndef process(v: Transcript) -> Transcript: return v\n"))
        self.assertIsNone(migrate.convert_node("from another import Model, ask\nModel('openai', 'x')\n"))

    def test_a_copy_of_the_earlier_token_program_becomes_a_cleaner_on_its_endpoint(self):
        text, notes = migrate.convert_program(PROGRAM, "10-cleanup.py")
        self.assertEqual(notes, [])
        self.assertIn('from gruve.post import Conversation, endpoints, prompt, run\n', text)
        self.assertIn('    chat = Conversation(system=prompt("system-prompt.md"))\n', text)
        self.assertIn('    reply = await endpoints.XAI_COMPLETIONS.send(chat, model="grok-4.20-0309-non-reasoning")\n', text)
        self.assertNotIn("subprocess", text)
        self.assertIsNone(migrate.convert_program(text, "10-cleanup.py"))
        # Her Codex copy: another model, a tier the supplied one did not have yet, the prompt in the file, a shorter wait.
        codex = (PROGRAM.replace("API = 'chat'", "API = 'responses'").replace("https://api.x.ai/v1/chat/completions", "https://chatgpt.com/backend-api/codex/responses")
                 .replace("MODEL = 'grok-4.20-0309-non-reasoning'", "MODEL = 'gpt-6.2-sol'\nSERVICE_TIER = 'ultrafast'  # None omits it.")
                 .replace("REASONING_EFFORT = None", "REASONING_EFFORT = 'low'").replace("'xai-oauth'", "'openai-codex'").replace("TIMEOUT = 60", "TIMEOUT = 30")
                 .replace("PROMPT = (Path(__file__).resolve().parent / 'system-prompt.md').read_text()", 'PROMPT = """Clean it.\nKeep "quotes".\n"""')
                 .replace("        body['reasoning'] = {'effort': REASONING_EFFORT}\n",
                          "        body['reasoning'] = {'effort': REASONING_EFFORT}\n    if SERVICE_TIER:\n        body['service_tier'] = SERVICE_TIER\n"))
        folder = self.write("Codex/system-prompt.md", "Another text.").parent
        text, notes = migrate.convert_program(codex, "10-cleanup.py", folder)
        self.assertIn('reply = await endpoints.CODEX_RESPONSES.send(chat, model="gpt-6.2-sol", effort=Effort.LOW, tier=Tier.ULTRAFAST, timeout=30)', text)
        self.assertIn('\nPROMPT = """Clean it.\nKeep "quotes".\n"""\n\n\nasync def process', text)
        self.assertIn("    chat = Conversation(system=PROMPT)\n", text)
        self.assertEqual(notes, ["the prompt is written in the file. system-prompt.md beside it has another text and is not read"])
        compile(text, "10-cleanup.py", "exec")
        (folder / "system-prompt.md").write_text('Clean it.\nKeep "quotes".\n')
        text, notes = migrate.convert_program(codex, "10-cleanup.py", folder)
        self.assertIn('Conversation(system=prompt("system-prompt.md"))', text)
        self.assertIn("is the same text as system-prompt.md", notes[0])
        # Another address and token command: the file builds its own endpoint.
        text, notes = migrate.convert_program(PROGRAM.replace("api.x.ai", "example.org").replace("'npi', 'token', 'xai-oauth'", "'pass', 'show', 'x'"), "c.py")
        self.assertIn('\nCLEANER = CompletionsEndpoint("CLEANER", "https://example.org/v1/chat/completions", TokenCommand((\'pass\', \'show\', \'x\')))\n', text)
        self.assertIn("reply = await CLEANER.send(chat, model=", text)
        compile(text, "c.py", "exec")
        self.assertIn("builds its own CompletionsEndpoint", notes[0])

    def test_a_program_that_only_started_as_the_supplied_one_is_left_with_what_is_its_own(self):
        own = PROGRAM.replace("def main():", "def unfence(text):\n    return text.strip('`')\n\n\ndef main():").replace(
            "    if not cleaned:\n", "    cleaned = unfence(cleaned)\n    if not cleaned:\n")
        with self.assertRaisesRegex(migrate.Unrecognised, r"steps of its own since: unfence\(\), main\(\)\. It keeps running as a script"):
            migrate.convert_program(own, "10-terminal.py")
        with self.assertRaisesRegex(migrate.Unrecognised, "'enormous' is not a setting CODEX_RESPONSES takes"):
            migrate.convert_program(PROGRAM.replace("API = 'chat'", "API = 'responses'").replace("'xai-oauth'", "'openai-codex'")
                                    .replace("https://api.x.ai/v1/chat/completions", "https://chatgpt.com/backend-api/codex/responses")
                                    .replace("REASONING_EFFORT = None", "REASONING_EFFORT = 'enormous'"), "c.py")
        self.assertIsNone(migrate.convert_program("#!/usr/bin/env python3\nimport sys\nsys.stdout.write(sys.stdin.read())\n", "x.py"))

    def test_a_file_with_only_transform_gets_a_process_function(self):
        text, _ = migrate.convert_function("import re\n\n\ndef transform(text):  # ✓ keep\n    return re.sub('a', 'b', text)\n\n\n"
                                           "if __name__ == '__main__':\n    print(transform('x'))\n")
        self.assertEqual(text, "import re\n\n\ndef process(text: str) -> str:  # ✓ keep\n    return re.sub('a', 'b', text)\n\n\n"
                               "if __name__ == '__main__':\n    print(process('x'))\n")
        self.assertEqual(migrate.convert_function("def transform(text: str) -> str:\n    return text\n")[0], "def process(text: str) -> str:\n    return text\n")
        self.assertIsNone(migrate.convert_function(text))
        with self.assertRaisesRegex(migrate.Unrecognised, "not a plain function of the text"):
            migrate.convert_function("def transform(text, more):\n    return text\n")
        # A script that runs by itself and that no graph calls keeps its name. The older step editor reads it by that name.
        script = self.write("Steps/10-tidy.py", "#!/usr/bin/env python3\nimport sys\ndef transform(text):\n    return text\nsys.stdout.write(transform(sys.stdin.read()))\n", 0o700)
        self.assertEqual([change.describe() for change in migrate.review(self.home)],
                         ["Steps/10-tidy.py · left as it is: it is a program of its own, without a process function. It keeps running as a script"])
        self.write("Uses/main.graph.py", graph("tidy = node('../Steps/10-tidy.py', said)", "deliver = paste(tidy)"), 0o700)
        change, = migrate.review(self.home)
        self.assertEqual(change.describe(), "Steps/10-tidy.py · rewritten: transform is now called process")
        migrate.rewrite(self.home, [change])
        self.assertEqual(script.stat().st_mode & 0o777, 0o700)
        self.assertIn("sys.stdout.write(process(sys.stdin.read()))", script.read_text())

    def library(self):
        self.write("Opus/main.graph.py", graph("clean = node('clean.py', said)", "deliver = paste(clean)"), 0o700)
        self.write("Opus/clean.py", OPUS)
        self.write("Opus/system-prompt.md", "Clean it.")
        self.write("Haiku/cleanup-haiku.py", CLEAN, 0o700)
        self.write("Haiku/system-prompt.md", "Clean it.")
        self.write("Haiku/spare.py", self.node("    return value.to('x')\n", "Value"))
        self.write("10-copy/10-copy.py", COPY, 0o700)
        self.write("10-copy/10-copy.md", "Copy it.")
        self.write("Codex/10-cleanup.py", "#!/usr/bin/env python3\nimport sys\nsys.stdout.write(sys.stdin.read().upper())\n", 0o755)
        self.write("Xai/10-cleanup.py", PROGRAM, 0o755)
        self.write("Xai/system-prompt.md", "Clean it.")
        self.write("Xai/shout.py", "def transform(text):\n    return text.upper()\n")
        self.write("New/main.graph.py", graph("deliver = paste(said)"), 0o700)
        self.write("New/edit.py", "from gruve.post import Transcript\ndef process(v: Transcript) -> Transcript: return v\n")
        self.write("Listed/10-cleanup.py", CLEAN, 0o700)
        self.write("Listed/system-prompt.md", "Clean it.")
        self.write("Listed/.chain.json", json.dumps(dict(version=1, stages=[dict(type="file", name="10-cleanup.py"), dict(type="trim")])))
        self.write(".trash/old/clean.py", OPUS)
        self.home.select_preset("Haiku")

    def tree(self):
        return {str(p.relative_to(self.root)): (p.lstat().st_mode & 0o777, p.read_bytes() if p.is_file() else None)
                for p in self.root.rglob("*")}

    async def test_a_library_is_reviewed_without_a_change_and_rewritten_only_as_reviewed(self):
        from .stand_in import StandIn
        self.library()
        before = self.tree()
        changes = migrate.review(self.home)
        self.assertEqual(before, self.tree())
        self.assertEqual([change.describe().split("\n")[0] for change in changes], [
            "10-copy/10-copy.py · becomes a node, with main.graph.py beside it to run it",
            "Codex/10-cleanup.py · left as it is: it is a program of its own, without a process function. "
            "It keeps running as a script",
            "Haiku/cleanup-haiku.py · becomes a node, with main.graph.py beside it to run it",
            "Haiku/spare.py · left as it is: it routes with .to(...), which is gone. Return a dataclass with one field for "
            "each output",
            "Listed/10-cleanup.py · rewritten with endpoints and a Conversation. It stays a step that runs as a script",
            "Opus/clean.py · rewritten with endpoints and a Conversation",
            "Xai/10-cleanup.py · becomes a node, with main.graph.py beside it to run it",
            "Xai/shout.py · rewritten: transform is now called process"])
        self.assertIn("note: its folder has a step list, and it stays one step of that list", changes[4].describe())
        self.assertIn("note: effort no longer follows the environment variable CLEANUP_EFFORT.", changes[2].describe())
        (self.root / "Opus/system-prompt.md").write_text("Clean it well.")  # A prompt is no part of the review.
        (self.root / "Opus/clean.py").write_text(OPUS + "# edited meanwhile\n")
        with self.assertRaisesRegex(ValueError, "changed since"):
            migrate.rewrite(self.home, changes)
        kept = migrate.rewrite(self.home, migrate.review(self.home))
        after = self.tree()
        self.assertEqual(kept.parent, self.root / ".before-conversion")
        self.assertEqual((kept / "Haiku/cleanup-haiku.py").read_text(), CLEAN)
        self.assertEqual({name for name in after if not name.startswith(".")} - set(before),
                         {"10-copy/main.graph.py", "Haiku/main.graph.py", "Xai/main.graph.py"})
        # A folder has one executable, its graph. The earlier script is the node it calls.
        self.assertEqual((after["Haiku/main.graph.py"][0], after["Haiku/cleanup-haiku.py"][0]), (0o700, 0o600))
        for name in ("Codex/10-cleanup.py", "Haiku/spare.py", "New/edit.py", ".trash/old/clean.py"):
            self.assertEqual(after[name], before[name])
        # A cleaner in a step list is still the executable step it was, now on the endpoints.
        self.assertEqual(after["Listed/10-cleanup.py"][0], 0o700)
        self.assertIn(b"endpoints.ANTHROPIC_MESSAGES.send(chat", after["Listed/10-cleanup.py"][1])
        self.assertTrue(source_files.model_info(after["Listed/10-cleanup.py"][1].decode()))
        self.assertEqual(after["Xai/shout.py"][1], b"def process(text: str) -> str:\n    return text.upper()\n")
        self.assertEqual(self.home.preset(), "Haiku")  # The selection is the folder, and that has not moved.
        self.assertEqual([c.describe().split(" · ")[0] for c in migrate.review(self.home)],
                         ["Codex/10-cleanup.py", "Haiku/spare.py"])
        # The converted folders run, and send what the earlier code sent.
        for name, url, model, system, settings in (
                ("Haiku", "https://api.anthropic.com/v1/messages", "claude-haiku-5-5", "Clean it.",
                 dict(thinking={"type": "disabled"}, output_config={"effort": "low"})),
                ("10-copy", "https://api.openai.com/v1/responses", "gpt-6-luna", "Copy it.",
                 dict(reasoning={"effort": "low"}, service_tier="priority")),
                ("Opus", "https://api.anthropic.com/v1/messages", "claude-opus-5-5", "Clean it well.",
                 dict(output_config={"effort": "low"})),
                ("Xai", "https://api.x.ai/v1/chat/completions", "grok-4.20-0309-non-reasoning", "Clean it.", {})):
            with self.subTest(name=name), StandIn("<transcript>Tidy words.</transcript>") as provider:
                from .runtime import Runtime
                from . import Transcript
                result = await Runtime(self.root).evaluate(self.root / name / "main.graph.py", Transcript(" teh words "))
                self.assertEqual(result.delivery, "Tidy words.")
                request, = provider.requests
                self.assertEqual((request.url, request.model, request.system), (url, model, system))
                self.assertEqual(request.turns, [("user", "<transcript>\nteh words\n</transcript>")])
                self.assertEqual({key: request.body[key] for key in settings}, settings)

    def test_a_failure_while_writing_puts_every_file_back(self):
        self.library()
        before = self.tree()
        changes = migrate.review(self.home)
        real, count = migrate.disk_files.save, []

        def failing(path, text):
            count.append(path)
            if len(count) == 6:
                raise OSError("disk full")
            real(path, text)
        with patch.object(migrate.disk_files, "save", failing), self.assertRaises(OSError):
            migrate.rewrite(self.home, changes)
        after = self.tree()
        self.assertEqual({name: value for name, value in after.items() if not name.startswith(".before")}, before)

    def test_the_command_reviews_then_rewrites_with_apply(self):
        from ..service import __main__ as cli
        self.library()
        before = self.tree()
        arguments = ["gruve", "--config", str(self.home.root / "config.toml"), "migrate-graphs"]
        with patch("sys.argv", arguments), patch("builtins.print") as shown:
            self.assertEqual(cli.main(), 0)
        lines = [call.args[0] for call in shown.call_args_list]
        self.assertEqual((lines[0], lines[-1]), ("Every post-processor is already a folder.", "Nothing was changed. Add --apply to convert."))
        self.assertIn("Opus/clean.py · rewritten with endpoints and a Conversation", lines)
        self.assertEqual(before, self.tree())
        with patch("sys.argv", [*arguments, "--apply"]), patch("builtins.print") as shown:
            self.assertEqual(cli.main(), 0)
        self.assertRegex(shown.call_args.args[0], r"^Rewritten\. The files as they were are in .*/\.before-conversion/\d{8}-\d{6}\.$")
        self.assertIn("endpoints.ANTHROPIC_MESSAGES.send(chat", (self.root / "Opus/clean.py").read_text())
