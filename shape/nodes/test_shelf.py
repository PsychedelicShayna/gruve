"""The folder as it is, files that move, and running what is in them."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from . import loading, running
from .shelf import LIBRARY, CannotDo, Shelf
from .world import Rehearsal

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
        for name in 'fresh.py', 'sub/deep.py', 'pipe.coco', 'lisp.hy':
            if name.endswith('.coco') and not shutil.which('coconut'):
                continue
            path = self.shelf.make(self.home / name)
            self.assertEqual(list(self.shelf.faces(path)), [path.stem], name)
            module = loading.load(path, self.home)
            self.assertEqual(getattr(module, path.stem)('hi'), 'hi', name)

    def test_the_examples_can_be_read_drawn_and_run(self):
        drawn = 0
        for path in sorted((LIBRARY / 'examples').iterdir()):
            if path.suffix not in loading.ENDINGS or path.suffix == '.coco' and not shutil.which('coconut'):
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
                world=Rehearsal(haste=0),
            )
            self.assertEqual((outcome.failures, outcome.is_lost), ([], False), path.name)
        self.assertGreaterEqual(drawn, 6)


class Running(InAFolder):
    def run_it(self, *arguments, said='hello'):
        return subprocess.run([sys.executable, '-m', 'gruve.shape.nodes.run', *arguments, '--home', self.home],
                              input=said, capture_output=True, text=True, timeout=30, env=os.environ)

    def test_a_rehearsal_says_what_would_happen(self):
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, '', 'would paste: hello\n'))

    def test_the_one_in_use_runs_if_none_is_named(self):
        self.assertEqual(self.run_it().returncode, 2)
        self.shelf.remember('state', {'in_use': 'main.py'})
        self.assertEqual(self.run_it().stderr, 'would paste: hello\n')

    def test_words_that_went_nowhere_are_an_error(self):
        (self.home / 'main.py').write_text(MAIN.replace('fix(said)', 'only_if(said, "never")'))
        self.assertEqual(self.run_it('main.py').returncode, 1)
        (self.home / 'main.py').write_text(MAIN + 'oh no')
        result = self.run_it('main.py')
        self.assertEqual((result.returncode, result.stderr), (1, 'invalid syntax (main.py, line 9)\n'))

    def test_what_comes_out_is_written_out(self):
        self.assertEqual(self.run_it('words/names.py:fix').stdout, 'hello')

    def test_for_real(self):
        (self.home / 'main.py').write_text(MAIN.replace('paste(fixed)', 'append(fixed, file="log/notes.md")'))
        self.assertEqual(self.run_it('main.py', '--for-real').returncode, 0)
        self.assertEqual((self.home / 'log/notes.md').read_text(), 'hello\n')

    def test_what_is_not_saved_yet_can_be_rehearsed(self):
        drafts = {str(self.home / 'words/names.py'): NAMES.replace('return said', 'return f"new {said}"'),
                  str(self.home / 'main.py'): MAIN.replace('paste(fixed)', 'trimmed := trim(fixed), paste(trimmed)')}
        result = self.run_it('main.py', '--events', said=json.dumps({'said': 'hello', 'drafts': drafts}) + '\n')
        events = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual([event['text'] for event in events if event['is'] == 'act'], ['new hello'])
        self.assertIn('trimmed', [event['at'] for event in events])
        self.assertEqual((self.home / 'main.py').read_text(), MAIN)

    def test_events(self):
        (self.home / 'words/names.py').write_text(NAMES.replace('return said', 'print("noise"); return said'))
        result = self.run_it('main.py', '--events', said=json.dumps({'said': 'hello'}) + '\n')
        events = [json.loads(line) for line in result.stdout.splitlines()]
        self.assertEqual([event['text'] for event in events if event['is'] == 'act'], ['hello'])
        self.assertEqual((events[-1]['is'], events[-1]['lost']), ('over', False))
        self.assertIn('noise', result.stderr)


if __name__ == '__main__':
    unittest.main()
