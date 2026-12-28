"""Running a post-processor from a shell, without the window."""
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from ...shape.nodes.shelf import LIBRARY

LAUNCHER = Path(__file__).with_name('gruve-post-processors')


class CommandTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        (self.home / 'by_address.py').write_bytes((LIBRARY / 'examples/by_address.py').read_bytes())

    def run_command(self, *arguments, said, cwd=None):
        env = os.environ | {'GRUVE_POST_PROCESSORS': str(self.home)}
        return subprocess.run([*arguments], env=env, input=said, capture_output=True, text=True, timeout=30, cwd=cwd)

    def test_it_runs_what_is_in_the_folder(self):
        for command in [sys.executable, '-m', 'gruve.apps.nodes'], [LAUNCHER]:
            result = self.run_command(*command, 'run', 'by_address.py', said='hello there')
            self.assertEqual((result.stdout, result.stderr, result.returncode), ('hello there', '', 0))
        result = self.run_command(LAUNCHER, 'run', 'by_address.py', said='note to self buy coffee')
        self.assertEqual((result.stdout, result.returncode), ('', 0))
        self.assertEqual((self.home / 'notes.md').read_text(), 'buy coffee\n')

    def test_it_runs_what_is_where_you_are(self):
        """In a folder that the window made, it is the folder that paths begin at, also from further inside."""
        with TemporaryDirectory() as other:
            inside = Path(other) / 'sorted'
            inside.mkdir()
            (Path(other) / '.gruve').mkdir()
            (inside / 'log.py').write_text(
                "from gruve import *\n\n\n@node\ndef log(said):\n    return (append(said, file='log.md'), said)[-1]\n")
            for cwd, file in (other, 'sorted/log.py'), (inside, 'log.py'), (None, inside / 'log.py'):
                result = self.run_command(LAUNCHER, 'run', file, said='hello', cwd=cwd)
                self.assertEqual((result.stdout, result.stderr), ('hello', ''))
            self.assertEqual((Path(other) / 'log.md').read_text(), 'hello\n' * 3)

    def test_a_file_that_is_not_there(self):
        result = self.run_command(LAUNCHER, 'run', 'other.py', said='hello')
        self.assertEqual((result.stdout, result.returncode), ('', 1))
        self.assertIn('other.py', result.stderr)


if __name__ == '__main__':
    unittest.main()
