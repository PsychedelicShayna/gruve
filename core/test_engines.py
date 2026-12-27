"""The Rust status bar has its own copy of the labels, until both can read one list."""
import re
import runpy
import sys
import unittest
from unittest.mock import patch
from pathlib import Path

from .engines import AFTER_STOP, ENGINE_LABELS, RECOGNITION, models
from ..service.engine_specs import engine_spec
from ..transcribe import batch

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

    def test_real_engine_arguments_reach_the_bound_model_without_a_microphone(self):
        for name, route in RECOGNITION.items():
            if route.mode != AFTER_STOP or route.provider not in ('assemblyai', 'soniox', 'openai'):
                continue
            argv = engine_spec(name, {})['argv']
            index = argv.index('-m') + 1
            with self.subTest(name=name), patch.object(sys, 'argv', argv[index:]), \
                    patch.object(batch, 'serve', return_value=0) as serve, \
                    patch('signal.signal'), self.assertRaises(SystemExit) as result:
                runpy.run_module(argv[index], run_name='__main__', alter_sys=True)
            self.assertEqual(result.exception.code, 0)
            self.assertEqual(serve.call_args.args[1].model, route.model)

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
