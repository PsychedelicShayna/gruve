import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import trial_menu


class TrialMenuTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.bin = Path(folder.name)
        for name in ('gruve', 'gruve-node-codex', 'number-one-codex'):
            (self.bin / name).touch(mode=0o700)
        self.voice = self.bin / 'number-one-codex'

    def test_starting_and_talking_are_separate_and_actions_use_the_trial(self):
        idle = dict(trial_menu.choices(self.bin, None, 'idle'))
        self.assertEqual(idle['Start Number One'], [self.voice, 'try'])
        self.assertNotIn('Talk once', idle)
        self.assertEqual(idle['Open Python Node'], [self.bin / 'gruve-node-codex'])
        on = dict(trial_menu.choices(self.bin, 'ready', 'sending audio'))
        self.assertNotIn('Start Number One', on)
        self.assertEqual(on['Turn off Number One'], [self.voice, 'off'])
        self.assertEqual(on['Stop this order or speech'], [self.voice, 'stop'])
        self.assertEqual(on['Type an order'][-1], self.voice)
        self.assertEqual(on['Talk once'], [self.voice, 'talk'])
        self.assertIsNone(on['Phone microphone · sending audio'])
        self.assertLessEqual(len(on), 7)

    def test_start_cannot_stop_a_trial_started_while_the_menu_was_open(self):
        running = subprocess.CompletedProcess([], 1, 'Trial already on.')
        with patch.object(trial_menu.sys, 'argv', [str(self.bin / 'gruve-menu-codex')]), \
                patch.object(trial_menu, 'status', return_value=None), \
                patch.object(trial_menu.phone_status, 'status', return_value='idle'), \
                patch.object(trial_menu.menu, 'choose', return_value=0), \
                patch.object(trial_menu.subprocess, 'run', return_value=running) as launch, \
                patch.object(trial_menu.menu, 'error') as error:
            trial_menu.main()
        launch.assert_called_once()
        self.assertEqual(launch.call_args.args[0], [self.voice, 'try'])
        error.assert_called_once_with('Trial already on.')

    def test_phone_row_refreshes_without_starting_voice(self):
        with patch.object(trial_menu.sys, 'argv', [str(self.bin / 'gruve-menu-codex')]), \
                patch.object(trial_menu, 'status', return_value=None), \
                patch.object(trial_menu.phone_status, 'status', side_effect=['pending', 'sending']), \
                patch.object(trial_menu.menu, 'choose', side_effect=[2, None]) as choose, \
                patch.object(trial_menu.os, 'execvp') as launch:
            trial_menu.main()
        launch.assert_not_called()
        self.assertIn('Phone microphone · sending', choose.call_args.args[1])

    def test_status_is_read_only_and_uses_json_from_the_trial(self):
        def response(cmd, **kwargs):
            self.assertEqual(cmd, [self.voice, 'status', '--json'])
            return subprocess.CompletedProcess(cmd, 0, json.dumps({'listening': 'Ready for a wake word'}))
        with patch.object(trial_menu.subprocess, 'run', response):
            self.assertEqual(trial_menu.status(self.voice), 'Ready for a wake word')
