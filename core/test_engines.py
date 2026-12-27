"""The Rust status bar has its own copy of the labels, until both can read one list."""
import re
import unittest
from pathlib import Path

from .engines import AFTER_STOP, ENGINE_LABELS, RECOGNITION, models
from ..service.engine_specs import engine_spec

VIEW = Path(__file__).resolve().parents[1] / 'apps/bar/src/view.rs'


class LabelsTest(unittest.TestCase):
    def test_file_models_have_distinct_launch_commands(self):
        commands = set()
        for name, route in RECOGNITION.items():
            if route.mode != AFTER_STOP:
                continue
            spec = engine_spec(name, {})
            self.assertEqual(spec['protocol'], 'jsonl')
            args = spec['argv']
            self.assertNotIn(tuple(args), commands)
            commands.add(tuple(args))
            if '--model' in args:
                self.assertEqual(args[args.index('--model') + 1], route.model)
            else:
                self.assertEqual(route.model, models(route.provider)[0])

    def test_unknown_engine_is_never_an_implicit_fallback(self):
        for name in ('assemblyai/whisper-1', 'soniox/typo', 'openai', 'local/unknown'):
            with self.assertRaises(ValueError):
                engine_spec(name, {})

    def test_the_status_bar_names_every_engine_the_same(self):
        labels = VIEW.read_text().partition('fn engine_label')[2].partition('custom =>')[0]
        shown = dict(re.findall(r'"([^"]+)" => "([^"]+)"', labels))
        self.assertEqual(shown, ENGINE_LABELS)


if __name__ == '__main__':
    unittest.main()
