import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from . import hub
from ..service.pipeline import Home


class PhoneTest(unittest.TestCase):
    LINE = 'voiceportald: peer=192.0.2.7:5 frames=1500 bytes=2880000 dropped=0 late=0 rejected={} output=ready'

    def test_says_which_way_the_audio_goes(self):
        self.assertEqual(hub.phone(self.LINE.format(0), 5), 'sending audio to this PC')
        self.assertEqual(hub.phone(self.LINE.format(1500), 5), 'two apps are sending, close one')
        self.assertEqual(hub.phone(self.LINE.format(0), 90), 'not sending')
        self.assertEqual(hub.phone('voiceportald: listening on [::]:47225', 5), 'not sending')


class HubTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.home = Home(self.root / 'home')
        self.flag = self.root / 'show-words'
        for name, value in (('show_words', lambda: self.flag), ('_voice', lambda: 'Phonon'), ('_phone', lambda: 'unknown'),
                            ('_sounds_on', lambda: False), ('_dictation', lambda runtime: {'engine': 'segments', 'engines': ['segments', 'xai']})):
            self.enterContext(patch.object(hub, name, value))

    def play(self, *choices):
        """Answer each menu in turn by the start of a row; None closes it."""
        shown, answers = [], iter(choices)

        def choose(title, rows, selected=0, message=None):
            shown.append((title, rows, selected))
            answer = next(answers)
            return None if answer is None else next(i for i, row in enumerate(rows) if row.startswith(answer))
        with patch.object(hub.menu, 'choose', choose):
            hub.hub(self.home, self.root)
        return shown

    def test_a_changed_setting_shows_at_once_and_stays_selected(self):
        shown = self.play('Show words', None)
        self.assertTrue(self.flag.exists())
        _, rows, selected = shown[1]
        self.assertTrue(rows[selected].startswith('Show words') and rows[selected].endswith('on'))

    def test_the_engine_is_changed_by_its_own_name(self):
        with patch.object(hub, 'request') as request:
            self.play('Speech to text', '○ Grok', None)
        request.assert_called_once_with(self.root, {'command': 'engine', 'name': 'xai'})

    def test_going_back_needs_a_second_yes(self):
        with patch.object(hub, 'revert') as revert:
            self.play('Go back', 'Stay', None)
            revert.assert_not_called()
            self.play('Go back', 'Go back')
            revert.assert_called_once_with()

    def test_a_failure_is_shown_and_the_menu_stays(self):
        with patch.object(hub.menu, 'error') as error, patch.object(hub, 'request', side_effect=RuntimeError('busy')):
            shown = self.play('Speech to text', '○ Grok', None)
        error.assert_called_once_with('GRUVE: busy')
        self.assertEqual(shown[-1][0], 'GRUVE')
