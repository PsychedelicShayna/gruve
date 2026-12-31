import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from . import generate
from ...service.pipeline import Home
from ...shape.filters.stages import preset_stages


STAGE = '#!/usr/bin/env python3\nimport sys\nsys.stdout.write(sys.stdin.read().strip())\n'
ACTION = ("#!/usr/bin/env python3\nfrom gruve.shape.vim.filter import main\n"
          "raise SystemExit(main('openrouter'))\n")


class GenerateTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Home(Path(temp.name))
        self.home.ensure()
        self.target = self.home.presets / 'reviewed'
        self.choose = self.enterContext(patch.object(generate.menu, 'choose'))
        self.prompt = self.enterContext(patch.object(generate.menu, 'prompt', return_value='Clean it'))
        self.model = self.enterContext(patch.object(generate.inference, 'generate'))
        self.viewer = self.enterContext(patch.object(generate.subprocess, 'run', side_effect=self.review))
        self.diffs = []

    def review(self, argv):
        self.assertEqual(argv[:3], ['alacritty', '-e', 'nvim'])
        self.assertIn('-M', argv)
        self.assertIn('set nomodeline', argv)
        self.diffs.append(Path(argv[-1]).read_text())
        Path(argv[-1] + '.opened').touch()
        return subprocess.CompletedProcess(argv, 0)

    def propose(self, files, *choices):
        self.model.return_value = json.dumps(files)
        self.choose.side_effect = choices

    def script(self, path, source=STAGE):
        path.write_text(source)
        path.chmod(0o750)
        return path

    def test_create_shows_whole_chain_and_prompt_without_executing(self):
        marker = self.home.root / 'must-not-exist'
        stage = STAGE + f'open({str(marker)!r}, "w").close()\n'
        files = {'20-format.py': STAGE, '10-clean.py': stage, 'prompt.md': 'Correct spelling.'}
        self.propose(files, 0, 1)
        self.assertTrue(generate.create(self.home, 'reviewed'))
        self.assertFalse(marker.exists())
        self.assertIsNone(self.home.preset())
        self.assertEqual([p.name for p in preset_stages(self.target)], ['10-clean.py', '20-format.py'])
        for name, content in files.items():
            self.assertEqual((self.target / name).read_text(), content)
            self.assertIn(name, self.diffs[0])
            self.assertIn(content.splitlines()[-1], self.diffs[0])
        self.assertFalse(os.access(self.target / 'prompt.md', os.X_OK))
        instructions, prompt = self.model.call_args.args
        self.assertIn('from gruve.shape.inference import generate, code', instructions)
        self.assertIn('lexicographic', instructions)
        self.assertEqual(json.loads(prompt)['request'], 'Clean it')

    def test_cancel_and_viewer_failure_never_publish(self):
        self.propose({'10.py': STAGE}, 0, None)
        self.assertFalse(generate.create(self.home, 'reviewed'))
        self.assertFalse(self.target.exists())
        self.propose({'10.py': STAGE}, 0)
        self.viewer.side_effect = lambda argv: subprocess.CompletedProcess(argv, 1)
        with self.assertRaisesRegex(RuntimeError, 'review'):
            generate.create(self.home, 'reviewed')
        self.assertFalse(self.target.exists())

    def test_reject_bad_proposals_without_running_or_reviewing(self):
        for files in [{'../escape.py': STAGE}, {'.hidden': STAGE}, {'keys.b64': STAGE},
                      {'10.py': '#!/usr/bin/env python3\nreturn 42'},
                      {'10.py': '#!/tmp/interpreter\nignored'}, {'10.py': STAGE + '\x00'},
                      {'10.py': STAGE + '\u202e'}, {'90-vim.action': ACTION}, {'10.py': 5}]:
            with self.subTest(names=list(files)), self.assertRaises(ValueError):
                self.propose(files, 0)
                generate.create(self.home, 'reviewed')
        self.viewer.assert_not_called()
        self.assertFalse(self.target.exists())

    def test_only_selected_sources_are_shared_and_other_files_survive(self):
        self.target.mkdir()
        stage = self.script(self.target / '10.py')
        prompt = self.target / 'prompt.md'
        prompt.write_text('Fix spelling')
        (self.target / 'notes.md').write_text('not selected')
        (self.target / 'private.md').write_text('not for the model')
        (self.target / 'env.md').write_text('not for the model')
        (self.target / 'data.md').write_bytes(b'\x00\x01')
        (self.target / 'other.md').write_text('export OPENAI_API_KEY="abc123-example"')
        (self.target / 'other2.md').write_text('XAI_API_KEY=abcdefgh')
        (self.target / 'redirect.md').symlink_to('private.md')
        self.home.select_preset('reviewed')
        self.propose({'10.py': STAGE + '# changed\n', 'prompt.md': 'Fix grammar'}, 0, 1, 3, 0, 1)
        self.assertTrue(generate.edit(self.home, 'reviewed'))
        context = json.loads(self.model.call_args.args[1])['files']
        self.assertEqual(context, {'10.py': STAGE, 'prompt.md': 'Fix spelling'})
        self.assertEqual(len(self.choose.call_args_list[1].args[1]), 4)
        self.assertIn('-Fix spelling', self.diffs[0])
        self.assertIn('+Fix grammar', self.diffs[0])
        self.assertEqual(prompt.read_text(), 'Fix grammar')
        self.assertEqual(stage.stat().st_mode & 0o777, 0o750)
        self.assertEqual((self.target / 'redirect.md').readlink(), Path('private.md'))
        self.assertEqual((self.target / 'data.md').read_bytes(), b'\x00\x01')
        self.assertEqual(self.home.preset(), 'reviewed')

    def test_unselected_file_cannot_be_replaced(self):
        self.target.mkdir()
        stage = self.script(self.target / '10.py')
        self.propose({'10.py': STAGE + '# changed\n'}, 0, 0)
        with self.assertRaisesRegex(ValueError, 'selected context'):
            generate.edit(self.home, 'reviewed')
        self.assertEqual(stage.read_text(), STAGE)
        self.viewer.assert_not_called()

    def test_preserve_unrelated_edits_but_abort_on_stale_source(self):
        self.target.mkdir()
        stage = self.script(self.target / '10.py')
        notes = self.target / 'notes.md'
        for path in [notes, stage]:
            def during_review(argv):
                path.write_text(STAGE + '# concurrent\n')
                return self.review(argv)
            self.viewer.side_effect = during_review
            self.propose({'10.py': STAGE + f'# editing {path.name}\n'}, 0, 1, 0, 1)
            if path == notes:
                self.assertTrue(generate.edit(self.home, 'reviewed'))
            else:
                with self.assertRaisesRegex(ValueError, 'changed during review'):
                    generate.edit(self.home, 'reviewed')
            self.assertEqual(path.read_text(), STAGE + '# concurrent\n')

    def test_approved_prompt_edit_waits_for_queued_executables(self):
        self.script(self.target)
        self.propose({'reviewed': STAGE + '# edited\n'}, 1, 0, 1)
        with generate.chain.scripts_in_use(self.home):
            with self.assertRaisesRegex(ValueError, "Dictation started"):
                generate.edit(self.home, 'reviewed')
        self.assertEqual(self.target.read_text(), STAGE)
        self.assertTrue(self.diffs)

    def test_single_executable_edited_in_place(self):
        self.script(self.target)
        self.propose({'reviewed': STAGE + '# edited\n'}, 1, 0, 1)
        self.assertTrue(generate.edit(self.home, 'reviewed'))
        self.assertTrue(self.target.is_file())
        self.assertEqual(self.target.read_text(), STAGE + '# edited\n')
        self.assertEqual(self.target.stat().st_mode & 0o777, 0o750)

    def test_action_requires_opt_in_and_must_be_last(self):
        self.propose({'90-vim.action': ACTION, '99.py': STAGE}, 1, 1)
        with self.assertRaisesRegex(ValueError, 'last stage'):
            generate.create(self.home, 'reviewed')
        self.assertFalse(self.target.exists())
        self.propose({'90-vim.action': ACTION}, 1, 1)
        self.assertTrue(generate.create(self.home, 'reviewed'))
        self.assertIn('exactly one final executable with suffix .action', self.model.call_args.args[0])
        self.assertNotIn('vim.filter', self.model.call_args.args[0])
        self.assertIn('No raw fallback', self.choose.call_args.kwargs['message'])
        self.propose({'90-vim.action': ACTION.replace('openrouter', 'openai')}, 1, 1, 0, 1)
        self.assertTrue(generate.edit(self.home, 'reviewed'))
        self.assertIn("main('openai')", (self.target / '90-vim.action').read_text())

    def test_failed_exchange_keeps_original_pipeline(self):
        self.target.mkdir()
        stage = self.script(self.target / '10.py')
        self.propose({'10.py': STAGE + '# edited\n', '20.py': STAGE}, 0, 1, 0, 1)
        with patch.object(generate.library, 'rename', side_effect=OSError('exchange failed')):
            with self.assertRaisesRegex(OSError, 'exchange failed'):
                generate.edit(self.home, 'reviewed')
        self.assertEqual(list(self.target.iterdir()), [stage])
        self.assertEqual(stage.read_text(), STAGE)
        self.assertFalse(list(self.home.presets.glob('.generate-*')))

    def test_bundled_cleanup_sources_are_selectable_but_bearer_literals_are_not(self):
        for name in ('cleanup-codex', 'cleanup-xai', 'cleanup-luna', 'cleanup-haiku'):
            path = self.home.presets / name / '10-cleanup.py'
            self.assertEqual(generate._source(path), path.read_text())
        self.target.mkdir()
        path = self.script(self.target / '10.py', STAGE + 'header = "Bearer ' + 'a' * 16 + '"\n')
        self.assertIsNone(generate._source(path))

    def test_concurrent_neighbor_replacement_during_staging_aborts(self):
        self.target.mkdir()
        stage = self.script(self.target / '10.py')
        notes = self.target / 'notes.md'
        notes.write_text('before')
        copytree = generate.shutil.copytree

        def replacing(*args, **kwargs):
            copytree(*args, **kwargs)
            replacement = self.home.root / 'replacement'
            replacement.write_text('updated outside the manager')
            replacement.replace(notes)

        self.propose({'10.py': STAGE + '# edited\n'}, 0, 1, 0, 1)
        with patch.object(generate.shutil, 'copytree', side_effect=replacing):
            with self.assertRaisesRegex(ValueError, 'changed while staging'):
                generate.edit(self.home, 'reviewed')
        self.assertEqual(notes.read_text(), 'updated outside the manager')
        self.assertEqual(stage.read_text(), STAGE)

    def test_replaced_presets_directory_during_review_is_not_followed(self):
        other = self.home.root / 'other'
        other.mkdir()

        def swap(argv):
            self.home.presets.rename(self.home.root / 'saved')
            self.home.presets.symlink_to(other)
            return self.review(argv)

        self.viewer.side_effect = swap
        self.propose({'10.py': STAGE}, 0, 1)
        with self.assertRaisesRegex(ValueError, 'directory changed'):
            generate.create(self.home, 'reviewed')
        self.assertEqual(list(other.iterdir()), [])
