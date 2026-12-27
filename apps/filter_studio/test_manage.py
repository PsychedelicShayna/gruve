import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from . import manage as filters
from ...service.pipeline import Home
from ...shape.filters import chain


launch = filters._launch


class FilterManagerTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.home = Home(self.root / 'config')
        self.home.presets.mkdir(parents=True)
        self.chain = self.home.presets / 'chain'
        self.chain.mkdir()
        self.first = self.script(self.chain / '10-first')
        self.second = self.script(self.chain / '20-second')
        (self.chain / 'notes').write_text('not a stage')
        self.single = self.script(self.home.presets / 'single')
        self.choose = self.enterContext(patch.object(filters.menu, 'choose'))
        self.prompt = self.enterContext(patch.object(filters.menu, 'prompt'))
        self.error = self.enterContext(patch.object(filters.menu, 'error'))
        self.launch = self.enterContext(patch.object(filters, '_launch'))

    @staticmethod
    def script(path):
        path.write_text('#!/bin/sh\ncat\n')
        path.chmod(0o700)
        return path

    def manage(self, *choices, name=None):
        self.choose.side_effect = choices
        self.prompt.return_value = name
        filters.manage(self.home)

    def luna(self, mode="preview"):
        step = dict(type="luna", mode=mode, repairs=True, context=True)
        chain.save(self.home, "chain", chain.load(self.home, "chain")["revision"], [step])

    def test_manager_discloses_luna_and_checks_for_changes_after_consent(self):
        self.luna()
        self.home.select_preset("single")
        self.manage(2, 0, 0)
        self.assertEqual(self.home.preset(), "single")
        self.assertIn("OpenAI", self.choose.call_args.kwargs["message"])
        self.assertIn("60 seconds", self.choose.call_args.kwargs["message"])

        def changed(title, *args, **kwargs):
            if title == "Use Luna?":
                self.luna("apply")
                return 1
            return 2 if title == "Post-processing filters" else 0

        self.choose.side_effect = changed
        filters.manage(self.home)
        self.assertEqual(self.home.preset(), "single")
        self.assertIn("pipeline changed", self.error.call_args.args[0])
        self.manage(2, 0, 1)
        self.assertEqual(self.home.preset(), "chain")

    def test_command_line_requires_explicit_opt_in_for_luna_only(self):
        self.luna()
        command = [Path(__file__).resolve().parents[2] / "service/bin/gruve",
                   "--config", self.home.root / "config.toml", "preset"]
        subprocess.run([*command, "single"], check=True, capture_output=True)
        declined = subprocess.run([*command, "chain"], text=True, capture_output=True)
        self.assertNotEqual(declined.returncode, 0)
        self.assertIn("--allow-luna", declined.stderr)
        self.assertIn("OpenAI", declined.stderr)
        self.assertEqual(self.home.preset(), "single")
        subprocess.run([*command, "chain", "--allow-luna"], check=True, capture_output=True)
        self.assertEqual(self.home.preset(), "chain")

    def test_menu_reflects_filesystem_and_raw(self):
        self.manage(2, 0)
        self.assertEqual(self.home.stages(), (self.first, self.second))
        self.manage(None)
        _, rows, selected, _ = self.choose.call_args.args
        self.assertEqual(rows[0], 'Create new filter')
        self.assertIn('Raw transcript', rows[1])
        self.assertEqual(rows[selected], '● chain  ·  pipeline')
        self.assertEqual(rows[3], '○ single  ·  file')
        self.manage(3, 0)
        self.assertEqual(self.home.stages(), (self.single,))
        self.manage(1)
        self.assertIsNone(self.home.preset())
        self.error.assert_not_called()

    def test_manual_creation_publishes_executable_without_activating(self):
        self.manage(0, 1, name='new filter')
        stage = self.home.presets / 'new filter' / '10-filter.py'
        self.launch.assert_called_once_with(stage.parent, 'nvim', '--', str(stage))
        output = subprocess.check_output([stage], input='hello\n', text=True)
        self.assertEqual(output, 'hello\n')
        self.assertIsNone(self.home.preset())
        self.assertFalse(any(p.name.startswith('.') for p in self.home.presets.iterdir()))

    def test_generation_review_and_failures_belong_to_generator(self):
        with patch('gruve.apps.filter_studio.generate.create') as create, patch('gruve.apps.filter_studio.generate.edit') as edit:
            self.manage(0, 0, name='generated')
            create.assert_called_once_with(self.home, 'generated')
            self.assertFalse((self.home.presets / 'generated').exists())
            edit.side_effect = RuntimeError('generation failed')
            self.manage(2, 1)
            edit.assert_called_once_with(self.home, 'chain')
            self.error.assert_called_once_with('gruve: generation failed')
            self.assertTrue(self.first.exists())

    def test_open_file_stage_or_directory_without_a_shell(self):
        self.launch.side_effect = launch
        popen = self.enterContext(patch('gruve.apps.filter_studio.manage.subprocess.Popen'))
        self.manage(2, 2, 1)
        self.assertEqual(popen.call_args.args[0], [
            'alacritty', '--working-directory', str(self.chain), '-e', 'nvim', '--', str(self.second)])
        self.manage(3, 2)
        self.launch.assert_called_with(self.single.parent, 'nvim', '--', str(self.single))
        self.manage(2, 3)
        self.assertEqual(popen.call_args.args[0], [
            'alacritty', '--working-directory', str(self.chain), '-e', 'npi-nightly'])
        self.assertNotIn('shell', popen.call_args.kwargs)
        self.manage(3, 3)
        self.launch.assert_called_with(self.home.presets, 'npi-nightly')
        self.error.assert_not_called()

    def test_rename_preserves_active_directory_single_file_and_nested_stage(self):
        self.home.select_preset('chain')
        self.manage(2, 5, name='first')
        self.assertEqual(self.home.preset(), 'first')
        self.home.select_preset('single')
        self.manage(3, 5, name='standalone')
        self.assertEqual(self.home.preset(), 'standalone')
        self.home.active_preset.unlink()
        self.home.active_preset.symlink_to('presets/first/20-second')
        self.manage(2, 5, name='again')
        self.assertEqual(self.home.stages(), (self.home.presets / 'again' / '20-second',))
        self.error.assert_not_called()

    def test_failed_link_update_rolls_back_rename(self):
        self.home.select_preset('chain')
        with patch('gruve.core.files.point', side_effect=OSError('denied')):
            self.manage(2, 5, name='renamed')
        self.error.assert_called_once()
        self.assertEqual(self.home.stages(), (self.first, self.second))
        self.assertFalse((self.home.presets / 'renamed').exists())

    def test_delete_requires_explicit_confirmation_and_resets_active_only(self):
        self.home.select_preset('chain')
        for choice in (None, 0):
            self.manage(2, 6, choice)
            self.assertTrue(self.first.exists())
            self.assertEqual(self.home.preset(), 'chain')
        self.manage(3, 6, 1)
        self.assertFalse(self.single.exists())
        self.assertEqual(self.home.preset(), 'chain')
        self.manage(2, 6, 1)
        self.assertIn('raw transcript', self.choose.call_args.kwargs['message'])
        self.assertFalse(self.chain.exists())
        self.assertFalse(os.path.lexists(self.home.active_preset))
        self.error.assert_not_called()

    def test_pending_recordings_keep_executable_paths_during_rename_and_delete(self):
        self.home.select_preset("chain")
        with filters.chain.scripts_in_use(self.home):
            self.manage(2, 5, name="replacement")
            self.assertIn("Dictation started", self.error.call_args.args[0])
            self.error.reset_mock()
            self.manage(2, 6, 1)
            self.assertIn("Dictation started", self.error.call_args.args[0])
        self.assertTrue(self.first.is_file())
        self.assertEqual(self.home.preset(), "chain")
        self.manage(2, 5, name="replacement")
        self.assertEqual(self.home.preset(), "replacement")

    def test_names_cannot_escape_clobber_or_change_action_semantics(self):
        broken = self.home.presets / 'broken'
        broken.symlink_to(self.root / 'missing')
        for name in ('', 'none', '.', '..', '../out', '/tmp/out', 'a/b', 'line\nbreak',
                     '.hidden', 'single', 'chain', 'broken'):
            with self.subTest(name=name), self.assertRaises((ValueError, FileExistsError)):
                filters.new_path(self.home, name)
        self.manage(3, 5, name='single.action')
        self.error.assert_called_once()
        self.assertTrue(self.single.exists())
        with self.assertRaises(FileExistsError):
            filters.rename(self.first, self.single)
        self.assertTrue(self.first.exists())
        self.assertTrue(broken.is_symlink())

    def test_non_link_marker_and_symlinked_presets_are_not_modified(self):
        self.home.active_preset.write_text('keep me')
        self.manage(1)
        self.assertEqual(self.home.active_preset.read_text(), 'keep me')
        self.home.active_preset.unlink()
        target = self.script(self.root / 'outside')
        self.single.unlink()
        self.single.symlink_to(target)
        self.manage(3, 6, 1)
        self.assertTrue(self.single.is_symlink())
        self.assertTrue(target.exists())
        (self.chain / 'link').symlink_to(target)
        self.manage(2, 0)
        self.assertIsNone(self.home.preset())
        self.assertEqual(self.error.call_count, 3)
        self.launch.assert_not_called()

    def test_symlinked_presets_root_is_not_initialized_or_mutated(self):
        outside = self.root / 'outside'
        self.home.presets.rename(outside)
        self.home.presets.symlink_to(outside)
        self.manage(0, 1, name='unwanted')
        self.error.assert_called_once()
        self.choose.assert_not_called()
        self.assertFalse((outside / 'unwanted').exists())

    def test_delete_does_not_remove_a_replacement_during_confirmation(self):
        def choose(title, rows, *args, **kwargs):
            if title == 'Delete filter?':
                self.chain.rename(self.root / 'original')
                self.chain.mkdir()
                return 1
            return 2 if title == 'Post-processing filters' else 6

        self.choose.side_effect = choose
        filters.manage(self.home)
        self.error.assert_called_once()
        self.assertTrue(self.chain.exists())
        self.assertTrue((self.root / 'original' / '10-first').exists())

    def test_rename_preserves_selected_stage_link_not_just_its_external_target(self):
        external = self.script(self.root / 'external')
        (self.chain / '20-link').symlink_to(external)
        self.home.active_preset.symlink_to('presets/chain/20-link')
        self.manage(2, 5, name='renamed')
        self.assertEqual(self.home.active_preset.readlink(), Path('presets/renamed/20-link'))
        self.assertEqual(self.home.stages(), (external,))
        self.error.assert_not_called()
