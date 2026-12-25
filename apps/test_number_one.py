import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import hub, number_one
from ..service.pipeline import Home


class NumberOneTest(unittest.TestCase):
    """The program is a script that writes down what it was asked, and is on while a file exists."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.program = self.root / 'gruve-converse'
        self.program.write_text('#!/bin/sh\ncd "$(dirname "$0")" || exit\n'
                                '[ "$1" = status ] || printf "%s\\n" "$*" >> asked\n'
                                '[ -e on ] || { echo "Conversations are off." >&2; exit 1; }\n')
        self.program.chmod(0o755)
        self.enterContext(patch.object(number_one, 'PROGRAM', self.program))

    def asked(self):
        asked = self.root / 'asked'
        return asked.read_text().splitlines() if asked.exists() else []

    def play(self, *choices):
        shown, answers = [], iter(choices)

        def choose(title, rows, selected=0, message=None):
            shown.append(rows)
            answer = next(answers)
            return None if answer is None else next(i for i, row in enumerate(rows) if row.startswith(answer))
        with patch.object(number_one.menu, 'choose', choose):
            return shown, number_one.number_one()

    def test_it_is_in_the_menu_only_if_it_is_installed(self):
        with patch.object(hub, '_dictation', lambda runtime: None), patch.object(hub, '_voice', lambda: ''), \
                patch.object(hub, '_phone', lambda: ''), patch.object(hub, '_sounds_on', lambda: False):
            home = Home(self.root / 'home')
            home.ensure()
            values = {name: value for name, value, _ in hub._rows(home, self.root)}
            self.assertEqual(values['Number One'], 'off')
            (self.root / 'on').touch()
            values = {name: value for name, value, _ in hub._rows(home, self.root)}
            self.assertEqual(values['Number One'], 'on')
            self.program.unlink()
            self.assertNotIn('Number One', [name for name, _, _ in hub._rows(home, self.root)])

    def test_while_it_is_off_it_can_only_be_turned_on(self):
        def turn_on():
            (self.root / 'on').touch()
        with patch.object(number_one, 'OFF', (('Turn on', '', turn_on),)):
            shown, is_done = self.play('Turn on', None)
        self.assertEqual(shown[0], ['Turn on'])
        self.assertIn('Turn off', shown[1])
        self.assertFalse(is_done)

    def test_the_menu_makes_room_for_whoever_talks(self):
        (self.root / 'on').touch()
        _, is_done = self.play('Talk')
        self.assertTrue(is_done)
        self.assertEqual(self.asked(), ['talk'])

    def test_a_failure_says_why(self):
        with self.assertRaisesRegex(RuntimeError, 'Conversations are off'):
            number_one.turn_off()

    def test_its_listener_gets_the_models_of_an_older_installation(self):
        old = self.root / 'eva-ears'
        old.mkdir()
        commands = []

        def run(args, **_):
            commands.append(args)
            return subprocess.CompletedProcess(args, 0, '', '')
        environment = {'XDG_DATA_HOME': str(self.root), 'GRUVE_LISTENER_HOME': '', 'GRUVE_LISTENER_MODELS': ''}
        with patch.object(number_one.subprocess, 'run', run), patch.dict(os.environ, environment):
            number_one.turn_on()
        start = next(command for command in commands if command[0] == 'systemd-run')
        self.assertIn(f'--setenv=GRUVE_LISTENER_MODELS={old}/models', start)

    def test_it_says_why_it_did_not_start(self):
        def run(args, **_):
            answers = {'journalctl': 'Choose a model first.\n', 'is-active': 'failed\n'}
            said = next((text for word, text in answers.items() if word in args), '')
            return subprocess.CompletedProcess(args, 1 if args[0] == str(self.program) else 0, said, '')
        with patch.object(number_one.subprocess, 'run', run), self.assertRaisesRegex(RuntimeError, 'Choose a model first'):
            number_one.turn_on()

    def test_typed_words_stay_words(self):
        (self.root / 'on').touch()
        orders = ['--help', 'say "$(touch evil)"; touch evil', 'back\\slash  and  spaces']
        subprocess.run(['bash', '--norc', '-c', number_one.TYPING, 'number-one', str(self.program)], cwd=self.root,
                       input='\n'.join(['', *orders]) + '\n', text=True, capture_output=True, check=True, timeout=10,
                       env={'PATH': os.environ['PATH'], 'HOME': str(self.root)})
        self.assertEqual(self.asked(), [f'say -- {order}' for order in orders])
        self.assertFalse((self.root / 'evil').exists())

