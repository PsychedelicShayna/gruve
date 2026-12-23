import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import call, patch

from .__main__ import Controller, local_voices, roster, select


class RosterPriorityTests(unittest.TestCase):
    def test_preferred_voices_precede_stable_provider_order(self):
        provider = [
            {'id': 'ara', 'name': 'Ara'},
            {'id': 'KEPLER', 'name': 'Kepler'},
            {'id': 'new-voice', 'name': 'New voice'},
            {'id': 'AlTaIr', 'name': 'Altair'},
        ]
        local = subprocess.CompletedProcess([], 0, stdout=(
            'em_alex\tem_alex\tspeed=1\tdefault=false\tlanguage=es\tlanguage_name=Spanish\tinitial_silence=0\n'
            'bm_lewis\tbm_lewis\tspeed=1\tdefault=false\tlanguage=en-gb\tlanguage_name=English (UK)\tinitial_silence=0\n'
            'af_sky\taf_sky\tspeed=1\tdefault=false\tlanguage=en-us\tlanguage_name=English (US)\tinitial_silence=0\n'
            'af_nicole\taf_nicole\tspeed=0.98\tdefault=true\tlanguage=en-us\tlanguage_name=English (US)\tinitial_silence=0\n'
            'am_adam\tam_adam\tspeed=1\tdefault=false\tlanguage=en-us\tlanguage_name=English (US)\tinitial_silence=0\n'
        ))
        with patch('gruve.speak.dispatch.__main__.local_command', return_value=local), \
                patch('gruve.speak.dispatch.__main__.xai.list_voices', return_value=provider):
            choices = roster()
            persisted = roster(preferred='local:bm_lewis')
        self.assertEqual([voice['id'] for voice in choices], [
            'local:af_nicole', 'local:af_sky', 'local:am_adam', 'local:bm_lewis', 'local:em_alex',
            'xai:AlTaIr', 'xai:KEPLER', 'xai:ara', 'xai:new-voice',
        ])
        self.assertEqual([voice['id'] for voice in persisted[:5]], [
            'local:bm_lewis', 'local:af_nicole', 'local:af_sky', 'local:am_adam', 'local:em_alex',
        ])


class PhononTests(unittest.TestCase):
    def test_only_phonon_skips_the_kokoro_card(self):
        local = subprocess.CompletedProcess([], 0, stdout=(
            'phonon-31m\tphonon-31m\tspeed=1\tlanguage=en\tlanguage_name=English\tinitial_silence=0\n'
            'phonon-31m-alt\taf_sky\tspeed=1\tlanguage=en-us\tlanguage_name=English (US)\tinitial_silence=0\n'
        ))
        with patch('gruve.speak.dispatch.__main__.local_command', return_value=local):
            voices = local_voices()
        self.assertEqual([voice['name'] for voice in voices], [
            'Local Phonon 31M · English', 'Local Kokoro · phonon-31m-alt · English (US)',
        ])
        args = SimpleNamespace(runtime=Path('runtime'))
        for index, voice in enumerate(voices):
            with self.subTest(choice=voice['id']), \
                    patch('gruve.speak.dispatch.__main__.request', return_value={'choice': 'local:phonon-31m'}) as request, \
                    patch('gruve.speak.dispatch.__main__.choose_local_voice', return_value={'speed': 1.2}) as card, \
                    patch('subprocess.run', side_effect=[
                        subprocess.CompletedProcess([], 0, stdout=json.dumps(voices), stderr=''),
                        subprocess.CompletedProcess([], 0, stdout=str(index)),
                    ]):
                select(args)
                expected = {'command': 'choose', 'choice': voice['id']}
                if index == 0:
                    card.assert_not_called()
                else:
                    card.assert_called_once_with(voice, {})
                    expected['tweaks'] = {'speed': 1.2}
                request.assert_called_with(args.runtime, expected)

    def test_phonon_persists_and_toggles_as_a_local_voice(self):
        choice = 'local:phonon-31m'
        idle = subprocess.CompletedProcess([], 0, stdout='speaking=false\nqueue_depth=0\n')
        with tempfile.TemporaryDirectory() as directory, \
                patch('gruve.speak.dispatch.__main__.roster', return_value=[{'id': choice}]), \
                patch('gruve.speak.dispatch.__main__.local_command', return_value=idle) as local:
            args = SimpleNamespace(state=Path(directory) / 'selection.json')
            args.state.write_text(json.dumps({'choice': 'local:af_sky'}))
            self.assertEqual(Controller(args).handle({'command': 'choose', 'choice': choice})['choice'], choice)
            self.assertEqual(local.call_args_list, [call('clear'), call('use', 'phonon-31m'), call('status')])
            controller = Controller(args)
            self.assertEqual(controller.choice, choice)
            local.reset_mock()
            controller.handle({'command': 'toggle'})
            self.assertEqual(local.call_args_list, [
                call('status'), call('use', 'phonon-31m'), call('toggle-primary'), call('status'),
            ])
            local.reset_mock()
            local.return_value = subprocess.CompletedProcess([], 0, stdout='speaking=false\nqueue_depth=1\n')
            controller.handle({'command': 'toggle'})
            self.assertEqual(local.call_args_list, [call('status'), call('clear'), call('status')])


if __name__ == '__main__':
    unittest.main()
