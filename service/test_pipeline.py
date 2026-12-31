"""The filesystem layout is the delivery contract."""
import asyncio
import os
import sys
import tempfile
import unittest
from pathlib import Path
from .pipeline import Execution, Home, deliver, run
from ..post import studio
from ..shape.filters import chain
from ..shape.filters.stages import post_entry
from ..shape.luna.session import Result


def script(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f'#!{sys.executable}\nimport sys\n{body}\n')
    path.chmod(0o755)
    return path


class PipelineTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.home = Home(self.root/'home')
        self.home.ensure()
        self.output = self.root/'output'
        script(self.home.inputs/'capture', f'open({str(self.output)!r}, "w").write(sys.stdin.read())')
        self.home.select_input('capture')

    def deliver(self, text):
        async def ignore(**_):
            pass
        warning = asyncio.run(deliver(self.home.resolve(), text, ignore))
        return self.output.read_text(), warning

    def test_preset_runs_executables_in_lexicographic_order_then_input_method(self):
        preset = self.home.presets/'chain'
        script(preset/'2-b', 'sys.stdout.write(sys.stdin.read() + "2")')
        script(preset/'1-a', 'sys.stdout.write(sys.stdin.read() + "1")')
        script(preset/'.hidden', 'sys.exit(9)')
        (preset/'notes.md').write_text('not executable, never run')
        self.home.select_preset('chain')
        self.assertEqual(self.deliver('x'), ('x12', None))
        # A preset link may also point at one executable.
        os.unlink(self.home.active_preset)
        os.symlink(preset/'2-b', self.home.active_preset)
        self.assertEqual(self.deliver('x'), ('x2', None))

    def test_failing_or_empty_stage_delivers_raw_transcript(self):
        for name, body in (('fails', 'sys.exit(3)'), ('empty', 'sys.stdin.read()')):
            with self.subTest(name):
                preset = self.home.presets/name
                script(preset/'1-mangle', 'sys.stdout.write("mangled")')
                script(preset/'2-bad', body)
                self.home.select_preset(name)
                text, warning = self.deliver('raw words')
                self.assertEqual(text, 'raw words')
                self.assertIn('2-bad', warning)

    def test_action_consumes_transformed_text_without_pasting(self):
        folder = self.home.presets/'commands'
        log = self.root/'command'
        script(folder/'10-trim', 'print(sys.stdin.read().strip().upper())')
        script(folder/'90-edit.action', f'open({str(log)!r}, "w").write(sys.stdin.read()); print("ignored")')
        self.home.select_preset('commands')
        asyncio.run(deliver(self.home.resolve(), ' undo ', self.ignore))
        self.assertEqual(log.read_text(), 'UNDO\n')
        self.assertFalse(self.output.exists())

    def test_luna_edits_the_words_before_a_graph_receives_them(self):
        studio.make_processor(self.home, 'journal', source=(
            'def process(value) -> Transcript:\n    return value.map(lambda text: "[" + text + "]")\n'))
        entry = post_entry(self.home.presets/'journal')
        for mode, expected in (('apply', '[blue folder]'), ('preview', '[red folder, Luna, make it blue]')):
            step = dict(type='luna', mode=mode, repairs=False, context=False)
            chain.save(self.home, 'journal', chain.load(self.home, 'journal')['revision'],
                       [step, dict(type='file', name=entry.name)])
            self.home.select_preset('journal')
            plan = self.home.resolve()
            self.assertEqual([plan.luna.mode, plan.stages[1].file], [mode, entry])
            execution = Execution(plan)
            warning = asyncio.run(deliver(plan, 'red folder, Luna, make it blue', self.ignore,
                                          edited=Result('blue folder'), execution=execution))
            self.assertIsNone(warning)
            self.assertEqual(self.output.read_text(), expected)
            self.assertEqual([step['outcome'] for step in execution.trace], ['ok', 'ok'])

    async def ignore(self, **_):
        pass

    def test_action_failure_never_pastes_or_runs_later_stages(self):
        folder = self.home.presets/'commands'
        action = script(folder/'90-edit.action', 'sys.exit(1)')
        self.home.select_preset('commands')
        for before in (None, 'sys.exit(1)', 'print(" ")'):
            if before:
                script(folder/'10-filter', before)
            with self.assertRaises(RuntimeError):
                asyncio.run(deliver(self.home.resolve(), 'delete', self.ignore))
            self.assertFalse(self.output.exists())
        script(folder/'99-stray', 'print("bad")')
        with self.assertRaises(ValueError):
            self.home.resolve()
        action.chmod(0o600)
        with self.assertRaises(ValueError):
            self.home.resolve()

    def test_symlink_cannot_hide_an_action(self):
        script(self.home.presets/'edit.py', 'sys.stdin.read()')
        (self.home.presets/'edit.action').symlink_to('edit.py')
        script(self.home.presets/'vim/90-vim.action', 'sys.stdin.read()')
        (self.home.presets/'mine').mkdir()
        (self.home.presets/'mine/90-edit').symlink_to('../vim/90-vim.action')
        for name in ('edit.action', 'mine'):
            with self.subTest(name), self.assertRaisesRegex(ValueError, r'\.action suffix'):
                self.home.select_preset(name)
            self.home.active_preset.symlink_to(f'presets/{name}')  # Made by hand, unchecked.
            with self.subTest(name), self.assertRaisesRegex(ValueError, r'\.action suffix'):
                self.home.resolve()
            self.home.active_preset.unlink()

    def test_timeout_has_a_message(self):
        with self.assertRaisesRegex(RuntimeError, 'sleep timed out after 0.05 s'):
            asyncio.run(run(['sleep', '5'], '', .05))

    def test_deleted_builtin_input_method_is_regenerated(self):
        self.home.select_input('ctrl-shift-v')
        (self.home.inputs/'ctrl-shift-v').unlink()
        pipeline = self.home.resolve()
        self.assertEqual(pipeline.input_method.name, 'ctrl-shift-v')
        self.assertIn('ctrl+shift+v', pipeline.input_method.read_text())
        self.assertTrue(os.access(pipeline.input_method, os.X_OK))

    def test_missing_active_input_link_defaults_to_ctrl_shift_v(self):
        self.home.active_input.unlink()
        self.assertEqual(self.home.resolve().input_method.name, 'ctrl-shift-v')


if __name__ == '__main__':
    unittest.main()
