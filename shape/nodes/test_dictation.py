"""Into the menu of GRUVE and out again. The settings folder here is a new one, and so is everything in it."""
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import types
import unittest
from unittest.mock import patch

from .dictation import Dictation

MINE = '''from gruve import *


@node
def loud(said):
    print('noise')
    if said == 'fail':
        raise ValueError('not this')
    return said.upper() if said != 'nothing' else None
'''


class Dictating(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root, self.home = Path(folder.name) / 'gruve', Path(folder.name) / 'mine'
        self.presets = self.root / 'presets'
        self.home.mkdir()
        (self.home / 'loud.py').write_text(MINE)
        self.target = f'{self.home / "loud.py"}:loud'
        self.dictation = Dictation(self.root)

    def make_menu(self):
        self.presets.mkdir(parents=True)
        other = self.presets / 'everyday'
        other.write_text('#!/bin/sh\ncat\n')
        other.chmod(0o755)
        self.dictation.use('everyday')

    def test_without_gruve_there_is_no_menu(self):
        self.assertFalse(self.dictation.is_there)
        self.assertEqual((self.dictation.find(self.target), self.dictation.used), ('', ''))
        self.assertFalse(self.root.exists())

    def test_in_and_out_leaves_everything_as_it_was(self):
        self.make_menu()
        before = {path.name: path.lstat().st_mtime_ns for path in self.presets.iterdir()}
        name = self.dictation.add(self.target, self.home)
        self.assertEqual((name, self.dictation.find(self.target)), ('loud.post.py', 'loud.post.py'))
        self.assertTrue(os.access(self.presets / name, os.X_OK))
        self.assertFalse(os.access(self.presets / 'loud/run.py', os.X_OK))
        self.assertEqual(self.dictation.used, 'everyday')  # To be in the menu is not to be chosen.
        self.dictation.use(name)
        self.assertEqual(self.dictation.used, name)
        self.assertEqual(self.dictation.add(self.target, self.home), name)  # Written again, and not twice.
        self.dictation.remove(self.target, 'everyday')
        self.assertEqual(self.dictation.used, 'everyday')
        self.assertEqual({path.name: path.lstat().st_mtime_ns for path in self.presets.iterdir()}, before)

    def test_what_others_made_is_not_touched(self):
        self.make_menu()
        (self.presets / 'loud').mkdir()
        (self.presets / 'loud/10-mine.py').write_text('mine')
        self.assertEqual(self.dictation.add(self.target, self.home), 'loud_2.post.py')
        self.dictation.use('loud_2.post.py')
        (self.presets / 'loud_2/more.txt').write_text('put here by someone')
        self.dictation.remove(self.target, 'gone since')
        self.assertEqual(self.dictation.used, '')
        self.assertEqual((self.presets / 'loud/10-mine.py').read_text(), 'mine')
        self.assertEqual([path.name for path in (self.presets / 'loud_2').iterdir()], ['more.txt'])

    def test_a_step_that_someone_changed_stays(self):
        self.make_menu()
        self.dictation.add(self.target, self.home)
        (self.presets / 'loud/run.py').write_text('mine now')
        with self.assertRaisesRegex(ValueError, 'changed by someone'):
            self.dictation.follow(self.home / 'loud.py', self.home / 'quiet.py', self.home)
        self.assertEqual((self.presets / 'loud/run.py').read_text(), 'mine now')

    def test_what_cannot_be_chosen_from_here_leaves_your_words(self):
        """Luna sends words away while someone speaks, so GRUVE itself asks each time before it is chosen."""
        self.make_menu()
        (self.presets / 'listening').mkdir()
        (self.presets / 'listening/.chain.json').write_text(json.dumps({'version': 1, 'stages': [
            {'type': 'luna', 'mode': 'preview', 'context': False, 'repairs': False}]}))
        self.dictation.presets.activate_preset('listening', lambda _: True)
        self.assertEqual(self.dictation.used, 'listening')
        self.dictation.use(self.dictation.add(self.target, self.home))
        self.dictation.remove(self.target, 'listening')
        self.assertEqual((self.dictation.used, os.path.lexists(self.root / 'active-preset')), ('', False))

    def test_the_step_starts_it_and_tells_nothing_from_a_failure(self):
        self.make_menu()
        self.dictation.add(self.target, self.home)
        post = types.ModuleType('gruve.post')
        post.Value = lambda text: types.SimpleNamespace(text=text)
        with patch.dict(sys.modules, {'gruve.post': post}):
            spec = importlib.util.spec_from_file_location('step', self.presets / 'loud/run.py')
            step = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(step)
        self.assertEqual(step.process(post.Value('hello')).text, 'HELLO')
        self.assertIsNone(step.process(post.Value('nothing')))
        with self.assertRaisesRegex(RuntimeError, 'not this'):
            step.process(post.Value('fail'))


if __name__ == '__main__':
    unittest.main()
