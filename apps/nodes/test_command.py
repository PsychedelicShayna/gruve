"""Running a post-processor from a shell, on a computer where the window was never opened."""
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


class CommandTests(unittest.TestCase):
    def setUp(self):
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)

    def run_command(self, *arguments):
        env = os.environ | {'GRUVE_POST_PROCESSORS': str(self.home / 'usual')}
        return subprocess.run([sys.executable, '-m', 'gruve.apps.nodes', 'run', *arguments], env=env,
                              input='um so jason works', capture_output=True, text=True, timeout=30)

    def test_the_first_run_finds_something_to_run(self):
        result = self.run_command('everyday.py', '--rehearse')
        self.assertEqual((result.stdout, result.returncode), ('um so JSON works', 0))

    def test_another_folder_leaves_the_usual_one_alone(self):
        result = self.run_command('everyday.py', '--rehearse', '--home', str(self.home / 'other'))
        self.assertEqual(result.stdout, 'um so JSON works')
        self.assertEqual([path.name for path in self.home.iterdir()], ['other'])


if __name__ == '__main__':
    unittest.main()
