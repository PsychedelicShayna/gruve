"""The folder as it is, files that move, and running what is in them."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

from ...core.process import birth
from . import loading, running
from .shelf import LIBRARY, CannotDo, Shelf
from .world import World

NAMES = '''from gruve import *


@node
def fix(said, rules=Text("prompts/fix.md")):
    """Corrects names."""
    return said
'''
MAIN = ('"""Mine."""\nfrom gruve import *\nfrom mine.words.names import fix\n\n\n@node\ndef main(said):\n'
        '    return (fixed := fix(said), paste(fixed))[-1]\n')


class InAFolder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        for name, text in (('main.py', MAIN), ('words/names.py', NAMES), ('prompts/fix.md', 'Fix it.')):
            (self.home / name).parent.mkdir(exist_ok=True)
            (self.home / name).write_text(text)
        self.shelf = Shelf(self.home)


class Shelves(InAFolder):
    def test_faces_come_from_where_they_are_written(self):
        names = self.shelf.names(self.home / 'main.py')
        self.assertEqual((names['fix'].path, names['fix'].module), (self.home / 'words/names.py', 'mine.words.names'))
        self.assertTrue(names['paste'].is_library)
        drawing = self.shelf.draw(self.home / 'main.py', 'main')
        self.assertEqual(
            ([part.id for part in drawing.parts], drawing.problems, drawing.results), (['fixed', 'paste'], (), ())
        )

    def test_every_name_the_library_offers_exists_and_is_documented(self):
        import gruve.shape.nodes as nodes
        for name in self.shelf.offered:
            self.assertTrue(hasattr(nodes, name), name)
        for name, known in self.shelf.library.items():
            self.assertTrue(known.face.doc, name)
        self.assertEqual({'ask', 'first', 'Model', 'paste'} - set(self.shelf.library), set())

    def test_a_node_from_another_file_is_imported_once(self):
        path, known = self.home / 'other.py', self.shelf.names(self.home / 'main.py')['fix']
        source, name = self.shelf.need('from gruve import *\n\n\n@node\ndef other(said): return said\n', path, known)
        self.assertEqual((source.split('\n')[1], name), ('from mine.words.names import fix', 'fix'))
        self.assertEqual(self.shelf.need(source, path, known), (source, 'fix'))
        source, name = self.shelf.need('def fix(): ...\n', path, known)
        self.assertEqual((source.split('\n')[0], name), ('from mine.words.names import fix as fix_2', 'fix_2'))

    def test_files_cannot_use_each_other_in_a_circle(self):
        main = self.shelf._known(self.home / 'main.py')['main']
        with self.assertRaisesRegex(CannotDo, 'already uses'):
            self.shelf.need(NAMES, self.home / 'words/names.py', main)

    def test_moving_a_file_corrects_the_lines_that_name_it(self):
        self.shelf.remember('positions', {'words/names.py:fix': {'a': [1, 2]}})
        changed = self.shelf.move(self.home / 'words/names.py', self.home / 'names.py')
        self.assertEqual(changed, [self.home / 'main.py'])
        self.assertIn('from mine.names import fix', (self.home / 'main.py').read_text())
        self.assertEqual(self.shelf.recall('positions'), {'names.py:fix': {'a': [1, 2]}})
        self.shelf.move(self.home / 'prompts', self.home / 'rules')
        self.assertIn('Text("rules/fix.md")', (self.home / 'names.py').read_text())
        self.assertEqual(self.shelf.draw(self.home / 'main.py', 'main').problems, ())

    def test_what_a_move_refuses(self):
        for target, reason in (
            ('main.py', 'already'),
            ('../out.py', 'outside'),
            ('two words.py', 'cannot be imported'),
        ):
            with self.assertRaisesRegex(CannotDo, reason):
                self.shelf.move(self.home / 'words/names.py', self.home / target)
        self.assertTrue((self.home / 'words/names.py').exists())

    def test_what_is_deleted_comes_back(self):
        trashed = self.shelf.delete(self.home / 'words')
        self.assertFalse((self.home / 'words').exists())
        self.assertEqual(self.shelf.restore(trashed), self.home / 'words')
        self.assertEqual((self.home / 'words/names.py').read_text(), NAMES)

    def test_new_files_work_as_they_are(self):
        for name in 'fresh.py', 'sub/deep.py':
            path = self.shelf.make(self.home / name)
            self.assertEqual(list(self.shelf.faces(path)), [path.stem], name)
            module = loading.load(path, self.home)
            self.assertEqual(getattr(module, path.stem)('hi'), 'hi', name)

    def test_the_examples_can_be_read_drawn_and_run(self):
        drawn = 0
        for path in sorted((LIBRARY / 'examples').iterdir()):
            if path.suffix != '.py':
                continue
            faces = self.shelf.faces(path)
            self.assertTrue(faces, path.name)
            for name, face in faces.items():
                if face.is_drawn:
                    drawn += 1
                    self.assertEqual(self.shelf.draw(path, name).problems, (), f'{path.name} {name}')
            module = loading.load(path, self.home)
            outcome = running.run(
                getattr(module, list(faces)[-1]),
                'One thing. And another, which is longer than that.',
                world=World(does=False, asks=False),
            )
            self.assertEqual((outcome.failures, bool(outcome.acts or outcome.words)), ([], True), path.name)
        self.assertGreaterEqual(drawn, 6)


class Running(InAFolder):
    def run_it(self, *arguments, said='hello'):
        return subprocess.run([sys.executable, '-m', 'gruve.shape.nodes.run', *arguments, '--home', self.home],
                              input=said, capture_output=True, text=True, timeout=30, env=os.environ)

    def test_it_is_a_filter(self):
        self.assertEqual(self.run_it('words/names.py:fix').stdout, 'hello')
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, 'hello', ''))

    def test_it_does_what_it_says_unless_it_only_rehearses(self):
        (self.home / 'main.py').write_text(MAIN.replace('paste(fixed)', 'append(fixed, file="log/notes.md")'))
        result = self.run_it('main.py', '--rehearse')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, '', 'would append: hello\n'))
        self.assertFalse((self.home / 'log').exists())
        self.assertEqual(self.run_it('main.py').returncode, 0)
        self.assertEqual((self.home / 'log/notes.md').read_text(), 'hello\n')

    def test_only_the_result_is_written(self):
        (self.home / 'words/names.py').write_text(NAMES.replace(
            'return said', 'import os; print("noise"); os.system("echo more"); return said'))
        result = self.run_it('main.py')
        self.assertEqual((result.stdout, sorted(result.stderr.split())), ('hello', ['more', 'noise']))

    def test_a_rehearsal_runs_no_program(self):
        (self.home / 'main.py').write_text(MAIN.replace('fix(said)', "command(said, run='tee side.txt')"))
        result = self.run_it('main.py', '--rehearse')
        self.assertEqual((result.stdout, result.stderr), ('hello', 'not asked: tee side.txt\n'))
        self.assertFalse((self.home / 'side.txt').exists())

    def test_only_a_failure_is_an_error(self):
        (self.home / 'main.py').write_text(MAIN.replace('fix(said)', 'only_if(said, "never")'))
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stdout), (0, ''))
        (self.home / 'words/names.py').write_text(NAMES.replace('return said', 'return said.nothing()'))
        (self.home / 'main.py').write_text(MAIN)
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stdout), (1, ''))
        self.assertIn("no attribute 'nothing' (line 7)", result.stderr)
        (self.home / 'main.py').write_text(MAIN + 'oh no')
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stderr), (1, 'invalid syntax (main.py, line 9)\n'))

    def test_the_canvas_gets_events_and_acts_wait(self):
        (self.home / 'words/names.py').write_text(NAMES.replace('return said', 'print("noise"); return said'))
        drafts = {str(self.home / 'main.py'): MAIN.replace(
            'paste(fixed)', 'trimmed := trim(fixed), append(trimmed, "log.md"), trimmed')}
        result = self.run_it('main.py', '--events', said=json.dumps({'said': 'hello', 'drafts': drafts}) + '\n')
        events = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual([(event['at'], event['text'], event['details']) for event in events if event['is'] == 'act'],
                         [('append', 'hello', {'file': 'log.md'})])
        self.assertFalse((self.home / 'log.md').exists())
        self.assertEqual(events[-1], {'is': 'over', 'at': '', 'words': 'hello', 'problem': ''})
        self.assertIn('noise', result.stderr)
        self.assertEqual((self.home / 'main.py').read_text(), MAIN)

    def test_ending_it_ends_the_programs_it_started(self):
        (self.home / 'main.py').write_text(MAIN.replace(
            'fix(said)', 'command(said, run="sleep 30 & echo $! > number; wait")'))
        process = subprocess.Popen(
            [sys.executable, '-m', 'gruve.shape.nodes.run', 'main.py', '--home', self.home], stdin=subprocess.PIPE)
        self.addCleanup(process.wait)
        self.addCleanup(process.kill)
        process.stdin.close()
        for _ in range(500):
            if (number := self.home / 'number').is_file() and number.read_text():
                break
            time.sleep(.02)
        process.terminate()
        self.assertEqual(process.wait(5), 143)
        for _ in range(100):  # The program is gone too, and whoever inherited it has noticed.
            if birth(int(number.read_text())) is None:
                break
            time.sleep(.02)
        else:
            self.fail('it is still running')


if __name__ == '__main__':
    unittest.main()
