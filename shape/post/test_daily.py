import io
import os
from pathlib import Path
import stat
import sys
import tempfile
import textwrap
import types
import unittest
from unittest.mock import patch

from . import daily
from .__main__ import main
from .envelope import Just
from .folders import Home
from .running import run
from .world import Live, Model, NotWired, Rehearsal, argv_of, program


def write(path, text, mode=None):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(text).lstrip('\n'), encoding='utf-8')
    if mode:
        path.chmod(mode)
    return path


class Case(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name) / 'post'
        self.root.mkdir()

    def graph(self, text, name='mine.py'):
        return write(self.root / name, text)

    def cli(self, *argv, said=''):
        out, err = io.StringIO(), io.StringIO()
        with patch.object(sys, 'stdin', io.StringIO(said)), patch.object(sys, 'stdout', out), patch.object(sys, 'stderr', err):
            code = main([str(arg) for arg in argv])
        return code, out.getvalue(), err.getvalue()


class ProgramTest(Case):
    def test_text_goes_through_a_program_and_comes_back(self):
        self.assertEqual(program(['tr', 'a-z', 'A-Z'], 'shout'), 'SHOUT')
        self.assertEqual(argv_of(('tr a-z "A Z"',)), ['tr', 'a-z', 'A Z'])
        self.assertEqual(argv_of(('fmt', '-w', 72)), ['fmt', '-w', '72'])
        with self.assertRaisesRegex(ValueError, 'which program'):
            argv_of(())

    def test_what_a_program_prints_comes_back_without_the_line_break_at_its_end(self):
        path = self.graph('''
            (
                wrapped := heard | through("fmt", "-w", "12"),
                pasted  := wrapped | paste,
            )
        ''')
        self.assertEqual(daily.deliver(path, self.root, 'one two three four'), 'one two\nthree four')

    def test_a_program_that_is_missing_or_fails_says_so(self):
        with self.assertRaisesRegex(RuntimeError, 'no-such-program-here: No such file'):
            program(['no-such-program-here'], '')
        with self.assertRaisesRegex(RuntimeError, 'sh ended with 3: it broke'):
            program(['sh', '-c', 'echo it broke >&2; exit 3'], '')
        with self.assertRaisesRegex(RuntimeError, 'did not end within 0.1 seconds'):
            program(['sleep', '5'], '', limit=0.1)

    def test_through_runs_in_a_test_too_and_a_cancelled_program_is_stopped(self):
        path = self.graph('''
            (
                loud := heard | through("tr a-z A-Z"),
                slow := heard | through("sleep", "5"),
                done := race(loud, slow) | paste,
            )
        ''')
        took, world = daily.take(path, text='abc', world=Rehearsal(speed=0))
        self.assertEqual((took['loud'].text, took.steps['slow'].state, world.effects[0].text), ('ABC', 'cancelled', 'ABC'))
        self.assertLess(took.seconds, 3)


class LiveTest(Case):
    def test_what_is_pasted_is_handed_over_and_the_rest_really_happens(self):
        seen = self.root / 'seen.txt'
        fake = write(self.root / 'bin' / 'notify-send', f'#!/bin/sh\nprintf "%s|" "$@" >> {seen}\n', 0o755)
        path = self.graph(f'''
            (
                words  := heard | tidy,
                kept   := words | log({str(self.root / "log.txt")!r}),
                ran    := words | command("tee", {str(self.root / "tee.txt")!r}),
                shown  := words | notify("Heard"),
                pasted := words | paste,
            )
        ''')
        with patch.dict(os.environ, PATH=f'{fake.parent}{os.pathsep}{os.environ["PATH"]}'):
            took, world = daily.take(path, text=' a  b ')
        self.assertEqual(daily.failures(took), [])
        self.assertEqual((world.pasted, world.out.getvalue()), ('a b', 'a b'))
        self.assertEqual(((self.root / 'log.txt').read_text(), (self.root / 'tee.txt').read_text()), ('a b\n', 'a b'))
        self.assertEqual(seen.read_text(), '--|Heard|a b|')
        self.assertEqual(sorted((effect.kind, effect.done) for effect in world.effects),
                         [('command', True), ('log', True), ('notify', True), ('paste', True)])

    def test_in_a_test_nothing_of_that_happens(self):
        path = self.graph(f'(heard | log({str(self.root / "log.txt")!r}) | command("touch", {str(self.root / "t")!r}) | paste,)')
        took, world = daily.take(path, text='a', world=Rehearsal(speed=0))
        self.assertEqual([(effect.kind, effect.done) for effect in world.effects],
                         [('log', False), ('command', False), ('paste', False)])
        self.assertEqual(sorted(entry.name for entry in self.root.iterdir()), ['mine.py'])

    def test_a_model_is_asked_through_the_gruve_it_runs_in(self):
        asked = []

        class DailyModel:
            def __init__(self, provider, name, **parts):
                self.said = (provider, name, parts)

        async def ask(model, text, *, instructions):
            asked.append((model.said, text, instructions[:7]))
            return text.upper()

        async def score(model, text, **questions):
            asked.append((model.said, text, questions))
            return {name: 0.25 for name in questions}

        models = types.SimpleNamespace(Model=DailyModel, ask=ask, score=score)
        path = self.graph('''
            (
                made   := heard | rewrite(Model("anthropic/claude-haiku-5-5", effort="medium", thinking=True)),
                luna   := heard | rewrite(Model("openai/gpt-6-luna", tier="flex")),
                marked := made | score("Is it loud?"),
                pasted := marked | paste,
            )
        ''')
        with patch.dict(sys.modules, {'gruve.post.models': models}):
            took, world = daily.take(path, text='hi')
        self.assertEqual((world.pasted, took['marked']['score'], took['luna'].text), ('HI', 0.25, 'HI'))
        self.assertIn((('anthropic', 'claude-haiku-5-5', dict(effort='medium', tier='default', thinking='adaptive')),
                       'hi', 'Rewrite'), asked)
        self.assertIn((('openai', 'gpt-6-luna', dict(effort='low', tier='flex', thinking='disabled')), 'hi', 'Rewrite'), asked)
        self.assertIn((('openai', 'gpt-6-luna', dict(effort='low', tier='priority', thinking='disabled')), 'HI',
                       {'answer': 'Is it loud?'}), asked)

    def test_the_model_that_loses_a_race_is_not_waited_for(self):
        import asyncio
        given_up = []

        async def ask(model, text, *, instructions):
            try:
                await asyncio.sleep(0.02 if model.name == 'quick' else 5)
            except asyncio.CancelledError:
                given_up.append(model.name)
                raise
            return f'{model.name}: {text}'

        models = types.SimpleNamespace(Model=lambda provider, name, **said: types.SimpleNamespace(name=name), ask=ask)
        path = self.graph('''
            (
                slow   := heard | rewrite(Model("openai/slow")),
                quick  := heard | rewrite(Model("openai/quick")),
                pasted := race(slow, quick) | paste,
            )
        ''')
        with patch.dict(sys.modules, {'gruve.post.models': models}):
            took, world = daily.take(path, text='hi')
        self.assertEqual((world.pasted, took.steps['slow'].state, given_up), ('quick: hi', 'cancelled', ['slow']))
        self.assertLess(took.seconds, 2)

    def test_where_gruve_has_no_model_client_the_node_fails_and_a_fallback_still_pastes(self):
        path = self.graph('''
            (
                made   := heard | rewrite,
                pasted := prefer(made, heard) | paste,
            )
        ''')
        with patch.dict(sys.modules, {'gruve.post.models': None}):
            took, world = daily.take(path, text='as heard')
            self.assertEqual(daily.deliver(path, text='as heard'), 'as heard')
        self.assertEqual((world.pasted, took.steps['made'].state), ('as heard', 'failed'))
        self.assertIn('no way to ask a model yet', daily.failures(took)[0])
        with patch.dict(sys.modules, {'gruve.post.models': None}), self.assertRaises(NotWired):
            Live().complete(Model(), 'p', 't')

    def test_a_decision_goes_to_the_decisions_client_gruve_has(self):
        path = self.graph('''
            (
                kind   := heard | judge("What is this?", ("prose", "command"), Model("openrouter/typesafe/jev-1.16")),
                pasted := kind.command | paste,
            )
        ''')
        with patch('gruve.shape.decisions.decide', return_value='command') as decide:
            self.assertEqual(daily.deliver(path, text='open it'), 'open it')
        decide.assert_called_once_with('openrouter', 'What is this?', 'open it', ['prose', 'command'])


class DeliverTest(Case):
    def test_nothing_pasted_is_none_and_a_failure_without_a_paste_is_raised(self):
        quiet = self.graph('(heard | when(lambda envelope: False) | paste,)', 'quiet.py')
        self.assertIsNone(daily.deliver(quiet, text='x'))
        broken = self.graph('def bad(text):\n    return 1 / 0\n(heard | bad | paste,)', 'broken.py')
        with self.assertRaisesRegex(daily.Unusable, 'bad_1: ZeroDivisionError'):
            daily.deliver(broken, text='x')
        wrong = self.graph('(heard | nowhere,)', 'wrong.py')
        with self.assertRaisesRegex(daily.Unusable, "wrong.py:1  NameError: name 'nowhere'"):
            daily.deliver(wrong, text='x')
        with self.assertRaisesRegex(daily.Unusable, 'gone.py'):
            daily.deliver(self.root / 'gone.py', text='x')

    def test_an_unfinished_file_beside_it_does_not_stop_a_post_processor_that_does_not_use_it(self):
        path = self.graph('(heard | upper | paste,)')
        self.graph('(\n    pasted := heard | paste\n', 'started.py')       # Saved half-written.
        self.assertEqual(daily.deliver(path, text='hello'), 'HELLO')
        self.assertEqual(self.cli('run', path, said='hello')[:2], (0, 'HELLO'))

    def test_names_from_the_folders_above_need_the_home(self):
        write(self.root / 'shared.py', 'def loud(text):\n    return text.upper()')
        path = self.graph('(heard | loud | paste,)', 'work/tickets.py')
        self.assertEqual(daily.deliver(path, self.root, 'a'), 'A')
        with self.assertRaisesRegex(daily.Unusable, "name 'loud' is not defined"):
            daily.deliver(path, text='a')


class CommandLineTest(Case):
    def test_run_is_a_filter_from_standard_input_to_what_is_pasted(self):
        path = self.graph('(\n    loud := heard | upper,\n    done := loud | paste,\n)')
        self.assertEqual(self.cli('run', path, said='hello'), (0, 'HELLO', ''))
        self.assertEqual(self.cli('run', path, '--text', 'again'), (0, 'AGAIN', ''))
        code, out, err = self.cli('run', path, '--trace', said='hello')
        self.assertEqual((code, out), (0, 'HELLO'))
        self.assertEqual(err, "heard := Just('hello')\nloud  := Just('HELLO')\ndone  := Just('HELLO')\n")

    def test_what_a_node_prints_is_kept_out_of_what_is_pasted(self):
        path = self.graph('print("reading the file")\n(heard | tap(print) | upper | paste,)')
        code, out, err = self.cli('run', path, said='Hi there')
        self.assertEqual((code, out), (0, 'HI THERE'))
        self.assertEqual(err, "reading the file\nJust('Hi there')\n")

    def test_a_test_run_prints_what_would_happen_and_does_nothing(self):
        path = self.graph(f'(\n    made := heard | rewrite,\n    kept := made | log({str(self.root / "log")!r}) | paste,\n)')
        code, out, err = self.cli('run', path, '--test', said='um hello')
        self.assertEqual((code, err), (0, ''))
        self.assertIn("made  := Just('Hello.', model='anthropic/claude-haiku-5-5')", out)
        self.assertIn("would log 'Hello.'\nwould paste 'Hello.'\n", out)
        self.assertFalse((self.root / 'log').exists())

    def test_failures_are_said_and_only_count_when_nothing_was_pasted(self):
        broken = self.graph('def bad(text):\n    return 1 / 0\n(made := heard | bad, done := made | paste,)', 'broken.py')
        self.assertEqual(self.cli('run', broken, said='x'), (1, '', 'made: ZeroDivisionError: division by zero\n'))
        saved = self.graph('def bad(text):\n    return 1 / 0\n(made := heard | bad, done := prefer(made, heard) | paste,)', 'saved.py')
        self.assertEqual(self.cli('run', saved, said='x'), (0, 'x', 'made: ZeroDivisionError: division by zero\n'))
        code, out, err = self.cli('run', self.root / 'gone.py')
        self.assertEqual((code, out), (2, ''))
        self.assertIn('gone.py', err)


class BridgeTest(Case):
    def test_two_files_in_gruves_own_form_point_at_the_saved_file(self):
        path = self.graph('(heard | upper | paste,)', 'shout.py')
        there = self.root.parent / 'gruve-presets'
        there.mkdir()
        graph, node = daily.write_bridge(path, there, self.root)
        self.assertEqual((graph.name, node.name), ('shout.post.py', 'shout.editor.py'))
        self.assertEqual((stat.S_IMODE(graph.stat().st_mode), stat.S_IMODE(node.stat().st_mode)), (0o700, 0o600))
        text = graph.read_text()
        for expected in ('from gruve.post import graph, node, paste, run, source', "made = node('shout.editor.py', said)",
                         'deliver = paste(made)', 'process = graph(deliver)', daily.MARK):
            self.assertIn(expected, text)
        compile(text, str(graph), 'exec')

        # The function file is what GRUVE's worker loads: run it as the worker would, by its process(value).
        names = {'__file__': str(node), '__name__': 'gruve_post_processor'}
        exec(compile(node.read_text(), str(node), 'exec'), names)
        self.assertEqual((names['FILE'], names['HOME']), (str(path), str(self.root)))

        class Value:
            def __init__(self, text):
                self.text = text

            def with_text(self, text):
                return Value(text)

        self.addCleanup(lambda: [sys.modules.pop(name) for name in list(sys.modules) if name.startswith('gruve_post_editor')])
        self.assertEqual(names['process'](Value('quiet')).text, 'QUIET')
        path.write_text('(heard | when(lambda envelope: False) | paste,)')
        os.utime(path, ns=(1, 1))
        self.assertIsNone(names['process'](Value('quiet')))   # Read again each time, and no paste is no value.

        # GRUVE shows only the kind of an error and its line. A file that is gone has a kind that says so.
        self.assertEqual(daily.bridge_for(path, there), (graph, node))
        moved = path.rename(path.with_name('loud.py'))
        with self.assertRaises(FileNotFoundError):
            names['process'](Value('quiet'))
        self.assertEqual(daily.bridge_for(path, there), (graph, node))   # Still there, for the file that is gone.
        self.assertIsNone(daily.bridge_for(moved, there))

    def test_a_file_of_someone_else_is_not_replaced(self):
        path = self.graph('(heard | paste,)', 'cleanup.py')
        there = self.root.parent / 'gruve-presets'
        there.mkdir()
        theirs = write(there / 'cleanup.post.py', 'process = None')
        with self.assertRaisesRegex(daily.Unusable, 'cleanup.post.py is already in .* was not written here'):
            daily.write_bridge(path, there)
        self.assertEqual((theirs.read_text(), sorted(entry.name for entry in there.iterdir())), ('process = None', ['cleanup.post.py']))
        theirs.unlink()
        daily.write_bridge(path, there)
        daily.write_bridge(path, there)   # Its own files are written again.
        with self.assertRaisesRegex(daily.Unusable, 'not a folder'):
            daily.write_bridge(path, there / 'nowhere')
        self.assertEqual(self.cli('use', path, there)[0], 0)

    def test_a_name_that_dictation_already_runs_is_not_given_to_another_file(self):
        mine = self.graph('(heard | upper | paste,)', 'personal/notes.py')
        other = self.graph('(heard | lower | paste,)', 'work/notes.py')
        there = self.root.parent / 'gruve-presets'
        there.mkdir()
        _, node = daily.write_bridge(mine, there, self.root)
        before = node.read_text()
        code, _, said = self.cli('use', self.root / 'nowhere' / 'notes.py', there)   # A path with a slip in it.
        self.assertEqual((code, node.read_text()), (2, before))
        self.assertIn('is not a post-processor that can be read', said)
        with self.assertRaisesRegex(daily.Unusable, f'notes.post.py in .* already runs {mine}'):
            daily.write_bridge(other, there, self.root)
        self.assertEqual((node.read_text(), daily.runs_now(node)), (before, mine))
        moved = mine.rename(mine.with_name('diary.py'))                # What it ran is gone: the name is free again.
        daily.write_bridge(other, there, self.root)
        self.assertEqual(daily.runs_now(node), other)
        self.assertIsNotNone(daily.bridge_for(other, there))
        self.assertIsNone(daily.bridge_for(moved, there))

    def test_nothing_is_written_through_a_link(self):
        path = self.graph('(heard | paste,)', 'cleanup.py')
        there = self.root.parent / 'gruve-presets'
        there.mkdir()
        outside = self.root.parent / 'outside.py'
        (there / 'cleanup.editor.py').symlink_to(outside)              # It points at nothing yet.
        with self.assertRaisesRegex(daily.Unusable, 'cleanup.editor.py in .* is a link'):
            daily.write_bridge(path, there)
        self.assertEqual((outside.exists(), sorted(entry.name for entry in there.iterdir())), (False, ['cleanup.editor.py']))
