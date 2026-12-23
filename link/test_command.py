import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

GRUVE = Path(__file__).resolve().parents[1] / 'service/bin/gruve'


class ReceiverCommand(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)
        (self.home / '.local/bin').mkdir(parents=True)

    def program(self, name):
        path = self.home / '.local/bin' / name
        path.write_text(f'#!/bin/sh\necho {name}\nprintf "%s\\n" "$@"\nexit 7\n')
        path.chmod(0o755)

    def gruve(self, *arguments):
        return subprocess.run([sys.executable, str(GRUVE), *arguments], env={**os.environ, 'HOME': str(self.home)},
                              capture_output=True, text=True, timeout=20)

    def test_pair_uses_plain_option_names_and_the_receivers_exit_code(self):
        self.program('voiceportald')
        result = self.gruve('pair', '--name', 'Desk phone', '--host', '192.0.2.10', '--port', '49000')
        self.assertEqual(result.stdout.splitlines(), ['voiceportald', '-pair', '-pair-name', 'Desk phone',
                                                      '-pair-host', '192.0.2.10', '-pair-port', '49000'])
        self.assertEqual(result.returncode, 7)

    def test_link_passes_everything_on_and_prefers_the_new_name(self):
        self.program('voiceportald')
        self.program('gruve-link')
        self.assertEqual(self.gruve('link', '-check-config').stdout.splitlines(), ['gruve-link', '-check-config'])

    def test_a_missing_receiver_says_how_to_install_it(self):
        result = self.gruve('pair')
        self.assertEqual(result.returncode, 1)
        self.assertIn('link/go/install.sh', result.stderr)
        self.assertNotIn('Traceback', result.stderr)


if __name__ == '__main__':
    unittest.main()
