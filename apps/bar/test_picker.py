import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import call, patch

from ...core.engines import ENGINE_LABELS, ENGINE_ORDER, engine_names
from ...service.pipeline import Home
from .picker import configure


class PickerTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.runtime = Path(directory.name)
        self.home = Home(self.runtime / 'home')
        self.catalog = {'engine': 'parakeet-classic', 'engines': engine_names(['custom'])}
        self.rofi = self.enterContext(patch('gruve.apps.menu.subprocess.run'))

    def choose(self, index):
        self.rofi.return_value = subprocess.CompletedProcess([], 0, f'{index}\n')
        configure(self.home, self.runtime)

    def menu(self):
        args, kwargs = self.rofi.call_args_list[0]
        selected = int(args[0][args[0].index('-selected-row') + 1])
        return kwargs['input'].splitlines(), selected

    def test_classic_picker_asks_before_activating_a_luna_pipeline(self):
        from ...shape.filters import chain
        self.home.ensure()
        (self.home.presets/"test-luna").mkdir()
        self.home.select_preset("none")
        stage = dict(type="luna", mode="apply", context=False, repairs=False)
        chain.save(self.home, "test-luna", chain.load(self.home, "test-luna")["revision"], [stage])
        for answer in (None, 0, 1):
            def choose(title, rows, *args, **kwargs):
                if title == "Dictation":
                    return rows.index("○ preset  test-luna")
                self.assertIn("OpenAI", kwargs["message"])
                return answer
            with patch("gruve.apps.menu.choose", choose):
                configure(self.home, self.runtime)
            self.assertEqual(self.home.preset(), "test-luna" if answer else None)

    def test_catalog_order_and_extras(self):
        names = engine_names(['zulu', 'xai', 'alpha', 'zulu', 'parakeet'])
        self.assertEqual(names, [*ENGINE_ORDER, 'alpha', 'zulu'])
        self.assertEqual([ENGINE_LABELS[name] for name in ENGINE_ORDER[:19]], [
            'AssemblyAI 3.7', 'Soniox v6', 'GPT Transcribe', '4o Mini STT', '4o STT', 'Whisper API',
            'Parakeet', 'Parakeet phrases', 'Nemotron EN', 'Parakeet v3', 'Whisper Base',
            'Whisper Turbo', 'Whisper Small', 'Grok',
            'Universal 2', 'Universal 3 Pro', 'Universal 3.5 Pro', 'Soniox v5', '4o Diarize',
        ])
        self.assertEqual(ENGINE_LABELS['segments-soniox'], 'Soniox v6 · Segmented')
        self.assertEqual(ENGINE_LABELS['segments-assemblyai'], 'AssemblyAI 3.7 · Segmented')

    @patch('gruve.apps.bar.picker.request')
    def test_engine_rows_preselect_current_and_send_id(self, request):
        request.side_effect = [self.catalog, {}]
        self.choose(2)
        rows, selected = self.menu()
        self.assertEqual(rows[0], '○ engine  AssemblyAI 3.7')
        self.assertEqual(rows[selected], '● engine  Parakeet phrases')
        self.assertEqual(rows[len(ENGINE_ORDER)], '○ engine  custom')
        self.assertIn(' input   ', rows[len(ENGINE_ORDER) + 1])
        self.assertEqual(request.call_args_list, [
            call(self.runtime, {'command': 'engines'}, reply=2),
            call(self.runtime, {'command': 'engine', 'name': 'openai/gpt-transcribe'}),
        ])

    @patch('gruve.apps.bar.picker.request')
    def test_rejected_switch_shows_error(self, request):
        request.side_effect = [self.catalog, RuntimeError('busy')]
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            self.choose(0)
        self.assertIn('-e', self.rofi.call_args.args[0])
        self.assertIn('busy', self.rofi.call_args.args[0][-1])

    def test_offline_picker_keeps_local_actions(self):
        self.home.ensure()
        old = self.home.input_method()
        inputs = self.home.input_names()
        new = next(name for name in inputs if name != old)
        self.choose(inputs.index(new))
        rows, selected = self.menu()
        self.assertEqual(rows[selected], f'● input   {old}')
        self.assertEqual(self.home.input_method(), new)
        self.assertFalse(any(' engine  ' in row for row in rows))
        self.assertIn('● preset  none (raw transcript)', rows)
        self.assertEqual(rows[-1], '  open config folder')

    @patch('gruve.apps.bar.picker.request')
    def test_multiline_name_is_one_row_and_keeps_its_id(self, request):
        name = 'custom\nengine'
        request.side_effect = [{'engine': name, 'engines': [name]}, {}]
        self.choose(0)
        rows, selected = self.menu()
        self.assertEqual(rows[selected], '● engine  custom engine')
        self.assertIn(' input   ', rows[1])
        request.assert_called_with(self.runtime, {'command': 'engine', 'name': name})
