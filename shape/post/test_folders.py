import os
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest

from .envelope import Just
from .folders import (EXAMPLES, GRAPH_FILE, Home, Spec, in_order, is_graph_text, read_layout, rewrite, would_loop,
                      write_wiring)
from .running import run
from .world import Rehearsal


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(textwrap.dedent(text).lstrip('\n'), encoding='utf-8')
    return path


class HomeCase(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name) / 'post'
        self.root.mkdir()
        self.home = Home(self.root)

    def run_graph(self, path, said, **answers):
        loaded = self.home.load(path)
        self.assertEqual(loaded.problems, [])
        world = Rehearsal(speed=0, answers=answers)
        return run(loaded.graph, Just(said), world, limit=10), world


class ScopeTest(HomeCase):
    def test_a_file_that_ends_with_an_expression_is_a_graph(self):
        self.assertTrue(is_graph_text('(heard | paste,)'))
        self.assertTrue(is_graph_text('"""Doc."""\ndef f(text): return text\n(heard | f,)'))
        self.assertFalse(is_graph_text('"""Only a docstring."""'))
        self.assertFalse(is_graph_text('def f(text): return text'))
        self.assertFalse(is_graph_text('(('))

    def test_every_public_function_of_a_file_is_a_node(self):
        path = write(self.root / 'mine.py', '''
            def loud(text, times=1):
                return text.upper() * times

            def _helper(text):
                return text

            twice = loud(times=2)
        ''')
        nodes, problems = self.home.nodes_in(path)
        self.assertEqual((sorted(nodes), problems), (['loud', 'twice'], []))
        self.assertEqual(nodes['twice'](Just('a')).text, 'AA')
        self.assertEqual(nodes['loud'].origin, (path, 1))

    def test_a_broken_file_is_a_problem_and_not_a_crash(self):
        path = write(self.root / 'broken.py', 'def f(text):\n    return (\n')
        nodes, problems = self.home.nodes_in(path)
        self.assertEqual(nodes, {})
        self.assertEqual((problems[0].line, problems[0].path), (2, path))
        write(self.root / 'works' / GRAPH_FILE, '(heard | paste,)')
        loaded = self.home.load(self.root / 'works' / GRAPH_FILE)
        self.assertIsNotNone(loaded.graph)
        self.assertEqual(len(loaded.problems), 1)

    def test_the_nearest_name_wins(self):
        write(self.root / 'voice.py', 'def voice(text):\n    return "shared"')
        write(self.root / 'one' / 'voice.py', 'def voice(text):\n    return "own"')
        own = write(self.root / 'one' / GRAPH_FILE, '(heard | voice,)')
        other = write(self.root / 'two' / GRAPH_FILE, '(heard | voice,)')
        self.assertEqual(self.run_graph(own, 'x')[0].result.text, 'own')
        self.assertEqual(self.run_graph(other, 'x')[0].result.text, 'shared')

    def test_moving_a_file_up_shares_it(self):
        node = write(self.root / 'one' / 'voice.py', 'def voice(text):\n    return "moved"')
        write(self.root / 'one' / GRAPH_FILE, '(heard | voice,)')
        other = write(self.root / 'two' / GRAPH_FILE, '(heard | voice,)')
        self.assertIn("name 'voice' is not defined", self.home.load(other).problems[0].message)
        self.home.move(node, self.root)
        self.assertEqual(self.run_graph(other, 'x')[0].result.text, 'moved')
        self.assertEqual(self.run_graph(self.root / 'one' / GRAPH_FILE, 'x')[0].result.text, 'moved')

    def test_an_asset_is_the_nearest_file_of_that_name(self):
        write(self.root / 'prompt.md', 'shared prompt')
        write(self.root / 'one' / 'prompt.md', 'own prompt')
        own = write(self.root / 'one' / GRAPH_FILE, '(heard | prefix(asset("prompt.md")),)')
        other = write(self.root / 'two' / GRAPH_FILE, '(heard | prefix(asset("prompt.md")),)')
        self.assertEqual(self.run_graph(own, '!')[0].result.text, 'own prompt!')
        self.assertEqual(self.run_graph(other, '!')[0].result.text, 'shared prompt!')
        missing = write(self.root / 'three' / GRAPH_FILE, '(heard | prefix(asset("nope.md")),)')
        self.assertIn('No file named nope.md', self.home.load(missing).problems[0].message)

    def test_a_graph_is_a_node_for_the_graphs_around_it(self):
        write(self.root / 'inner' / GRAPH_FILE, '"""Make it loud."""\n(heard | upper,)')
        write(self.root / 'single.py', '(heard | suffix("!"),)')
        outer = write(self.root / 'outer' / GRAPH_FILE, '(heard | inner | single | paste,)')
        take, world = self.run_graph(outer, 'a')
        self.assertEqual((take.result.text, world.effects[0].text), ('A!', 'A!'))
        loaded = self.home.load(outer)
        self.assertEqual((loaded.graph.placed[0].node.kind, loaded.graph.placed[0].node.__doc__), ('graph', 'Make it loud.'))

    def test_a_graph_inside_itself_is_a_problem(self):
        path = write(self.root / 'a' / GRAPH_FILE, '(inner := heard | b,)')
        write(self.root / 'b' / GRAPH_FILE, '(heard | a,)')
        take = run(self.home.load(path).graph, Just('x'), Rehearsal(speed=0))
        self.assertEqual(take['inner'].why, 'a_1: RecursionError: a is placed inside itself')


class LoadTest(HomeCase):
    def test_names_text_gates_and_the_result_come_from_the_tuple(self):
        path = write(self.root / 'g' / GRAPH_FILE, '''
            """Doc."""

            def own(text):
                return text + "?"

            (
                words := heard | tidy,
                asked := words | own,
                kind  := asked | judge("Which?", ("a", "b")),
                done  := race(kind.a, words) | paste,
            )

            # layout: heard=10,20 words=30,-40
        ''')
        loaded = self.home.load(path)
        self.assertEqual(loaded.problems, [])
        self.assertEqual([(s.name, s.text, s.inputs, s.gate) for s in loaded.specs()], [
            ('words', 'tidy', [('heard', None)], 'each'),
            ('asked', 'own', [('words', None)], 'each'),
            ('kind', 'judge("Which?", ("a", "b"))', [('asked', None)], 'each'),
            ('done', 'paste', [('kind', 'a'), ('words', None)], 'race')])
        self.assertEqual((loaded.result, loaded.span, loaded.cannot_rewrite), ('done', (6, 11), ''))
        self.assertEqual(loaded.layout, {'heard': (10, 20), 'words': (30, -40)})
        self.assertEqual(loaded.graph.__doc__, 'Doc.')

    def test_text_that_is_not_saved_can_be_loaded(self):
        path = write(self.root / 'g.py', '(heard | paste,)')
        loaded = self.home.load(path, '(shown := heard | upper,)')
        self.assertEqual([(s.name, s.text) for s in loaded.specs()], [('shown', 'upper')])

    def test_a_mistake_names_its_line(self):
        path = write(self.root / 'g.py', '(\n    a := heard | tidy,\n    b := a | nowhere,\n)')
        loaded = self.home.load(path)
        self.assertEqual((loaded.problems[0].line, loaded.problems[0].message),
                         (3, "NameError: name 'nowhere' is not defined"))
        self.assertEqual([s.name for s in loaded.specs()], ['a'])
        self.assertEqual(self.home.load(path, '(').problems[0].line, 1)

    def test_edges_made_by_other_code_can_be_drawn_but_not_rewritten(self):
        path = write(self.root / 'g.py', '''
            last = heard
            for _ in range(3):
                last = last | suffix("!")
            (last | paste,)
        ''')
        loaded = self.home.load(path)
        self.assertEqual(len(loaded.graph.placed), 4)
        self.assertIn('cannot rewrite', loaded.cannot_rewrite)
        self.assertEqual(self.run_graph(path, 'a')[0].result.text, 'a!!!')

    def test_a_change_on_disk_is_seen(self):
        path = write(self.root / 'g.py', '(heard | upper,)')
        self.assertEqual(self.run_graph(path, 'a')[0].result.text, 'A')
        write(path, '(heard | suffix("!!"),)')
        os.utime(path, ns=(1, 1))
        self.assertEqual(self.run_graph(path, 'a')[0].result.text, 'a!!')


class RewriteTest(HomeCase):
    def test_the_tuple_is_written_with_one_name_for_each_node(self):
        specs = [Spec('words', 'tidy', [('heard', None)]),
                 Spec('a', 'upper', [('words', None)]), Spec('b', 'lower', [('words', None)]),
                 Spec('done', 'paste', [('a', None), ('b', 'yes')], 'race'), Spec('spare', 'speak', [])]
        self.assertEqual(write_wiring(specs, 'done'), [
            '(',
            '    words := heard | tidy,',
            '    a     := words | upper,',
            '    b     := words | lower,',
            '    done  := race(a, b.yes) | paste,',
            '    spare := unwired | speak,',
            '    done,',
            ')'])
        self.assertEqual(write_wiring([]), ['(', '    heard,', ')'])
        self.assertEqual(write_wiring([Spec('a', 'tidy', [('heard', None), ('heard', None)])])[1],
                         '    a := each(heard, heard) | tidy,')

    def test_nodes_are_put_after_what_feeds_them(self):
        specs = [Spec('b', 'upper', [('a', None)]), Spec('a', 'tidy', [('heard', None)])]
        self.assertEqual([s.name for s in in_order(specs)], ['a', 'b'])
        with self.assertRaises(ValueError):
            in_order([Spec('a', 'tidy', [('b', None)]), Spec('b', 'tidy', [('a', None)])])
        self.assertTrue(would_loop(specs, 'b', 'a'))
        self.assertFalse(would_loop(specs, 'a', 'b'))

    def test_rewriting_keeps_everything_around_the_tuple(self):
        path = write(self.root / 'g.py', '''
            """Doc."""
            # A comment that stays.

            def own(text):
                return text + "?"

            (
                a := heard | own,
            )

            # layout: heard=1,2 a=3,4
        ''')
        loaded = self.home.load(path)
        specs = loaded.specs() + [Spec('b', 'rewrite(Model("openai/gpt-6-luna"))', [('a', None)])]
        text = rewrite(loaded, specs, 'b', {'heard': (1, 2), 'a': (3, 4), 'b': (50.4, 60), 'gone': (0, 0)})
        self.assertEqual(text, textwrap.dedent('''
            """Doc."""
            # A comment that stays.

            def own(text):
                return text + "?"

            (
                a := heard | own,
                b := a | rewrite(Model("openai/gpt-6-luna")),
            )

            # layout: heard=1,2 a=3,4 b=50,60
        ''').lstrip('\n'))
        again = self.home.load(path, text)
        self.assertEqual((again.problems, [s.name for s in again.specs()], again.result), ([], ['a', 'b'], 'b'))
        self.assertEqual(rewrite(again, again.specs(), again.result, again.layout), text)

    def test_every_example_is_written_back_as_it_was_read(self):
        home = Home(self.root, EXAMPLES)
        graphs = home.post_processors(EXAMPLES)
        self.assertGreaterEqual(len(graphs), 6)
        for path in graphs:
            with self.subTest(path.name if path.name != GRAPH_FILE else path.parent.name):
                loaded = home.load(path)
                self.assertEqual([str(p) for p in loaded.problems], [])
                again = home.load(path, rewrite(loaded, loaded.specs(), loaded.result, loaded.layout))
                self.assertEqual([(s.text, s.inputs, s.gate) for s in again.specs()],
                                 [(s.text, s.inputs, s.gate) for s in loaded.specs()])
                self.assertEqual(again.result, loaded.result)
                self.assertEqual(read_layout(again.text).keys() - {'heard'}, {s.name for s in again.specs()})


class FilesTest(HomeCase):
    def test_a_new_home_starts_with_a_post_processor_and_the_shared_prompt(self):
        home = Home(self.root / 'fresh')
        home.ensure()
        self.assertEqual(sorted(p.name for p in home.root.iterdir()), ['cleanup', 'system-prompt.md'])
        loaded = home.load(home.root / 'cleanup' / GRAPH_FILE)
        self.assertEqual((loaded.problems, loaded.cannot_rewrite), ([], ''))
        home.ensure()

    def test_examples_cannot_be_changed_but_can_be_copied(self):
        example = EXAMPLES / 'fastest'
        self.assertTrue(self.home.read_only(example))
        self.assertIn('example', self.home.load(example / GRAPH_FILE).cannot_rewrite)
        with self.assertRaises(PermissionError):
            self.home.trash(example)
        with self.assertRaises(PermissionError):
            self.home.move(example, self.root)
        copy = self.home.duplicate(example)
        self.assertEqual((copy, self.home.duplicate(example)), (self.root / 'fastest', self.root / 'fastest_1'))
        self.assertEqual(self.home.load(copy / GRAPH_FILE).cannot_rewrite, '')
        self.assertEqual(self.home.shown(copy / GRAPH_FILE), 'post/fastest/graph.py')
        self.assertEqual(self.home.shown(example), 'examples/fastest')

    def test_which_one_dictation_uses_is_one_line_in_a_file(self):
        self.assertIsNone(self.home.in_use)
        folder = write(self.root / 'a' / GRAPH_FILE, '(heard | paste,)')
        single = write(self.root / 'b.py', '(heard | paste,)')
        self.home.use(folder)
        self.assertEqual(((self.root / 'in-use').read_text(), self.home.in_use), ('a\n', folder))
        self.home.use(single)
        self.assertEqual(self.home.in_use, single)
        self.home.use(None)
        self.assertIsNone(self.home.in_use)

    def test_deleting_moves_into_the_trash_of_the_home(self):
        path = write(self.root / 'a' / GRAPH_FILE, '(heard | paste,)')
        self.home.trash(path.parent)
        self.assertFalse(path.exists())
        self.assertEqual(len(list((self.root / '.trash').iterdir())), 1)
        self.assertEqual(self.home.post_processors(), [])

    def test_a_folder_cannot_be_moved_into_itself_or_over_a_file(self):
        write(self.root / 'a' / 'x.py', '')
        write(self.root / 'x.py', '')
        with self.assertRaises(ValueError):
            self.home.move(self.root / 'a', self.root / 'a')
        with self.assertRaises(FileExistsError):
            self.home.move(self.root / 'a' / 'x.py', self.root)


class CompileTest(HomeCase):
    def test_one_file_holds_every_node_graph_and_asset_and_runs_alone(self):
        write(self.root / 'prompt.md', 'Shared words. ')
        write(self.root / 'shared.py', 'def loud(text):\n    return text.upper()')
        write(self.root / 'inner' / GRAPH_FILE, '"""Inner."""\n(heard | loud | prefix(asset("prompt.md")),)')
        write(self.root / 'outer' / 'own.py', 'def own(text):\n    """Own."""\n    return text + "!"')
        outer = write(self.root / 'outer' / GRAPH_FILE, '''
            """Outer."""

            (
                a := heard | inner,
                b := a | own | paste,
            )
        ''')
        text = self.home.compile(outer)
        for expected in ('def loud(text):', '@graph\ndef inner(heard):', '@node\ndef own(text):',
                         "ASSETS = {\n    'prompt.md': 'Shared words. ',", 'b := a | own | paste,', 'main(outer)'):
            self.assertIn(expected, text)
        compiled = write(self.root.parent / 'compiled.py', text)
        root = Path(__file__).resolve().parents[2]
        env = {**os.environ, 'PYTHONPATH': str(root / 'core' / 'python')}
        done = subprocess.run([sys.executable, '-P', str(compiled)], input='hi', capture_output=True, text=True, env=env)
        self.assertEqual((done.stdout, done.stderr, done.returncode), ('Shared words. HI!', '', 0))
        shown = subprocess.run([sys.executable, '-P', str(compiled), '--rehearse'], input='hi', capture_output=True,
                               text=True, env=env)
        self.assertIn("b := Just('Shared words. HI!')", shown.stdout)
        self.assertIn("would paste: 'Shared words. HI!'", shown.stdout)

    def test_a_graph_with_problems_is_not_compiled(self):
        path = write(self.root / 'g.py', '(heard | nowhere,)')
        with self.assertRaisesRegex(ValueError, 'nowhere'):
            self.home.compile(path)
