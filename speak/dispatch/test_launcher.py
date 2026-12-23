"""The installed command must reach the dispatcher, and the dispatcher its own helpers."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

LAUNCHER = Path(__file__).resolve().parents[2] / 'service/bin/gruve'


class LauncherTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.environment = {key: value for key, value in os.environ.items() if key not in ('PYTHONPATH', 'BNUUY_VOICE_ACCESS_TOKEN_FILE')}
        self.environment |= {'HOME': str(self.root), 'XDG_CACHE_HOME': str(self.root), 'XDG_RUNTIME_DIR': str(self.root)}

    def run_command(self, command, *arguments):
        return subprocess.run([command, *arguments], env=self.environment, cwd=self.root,
                              capture_output=True, text=True, timeout=20)

    def test_both_names_start_the_dispatcher(self):
        old = self.root / 'bnuuy-voice'
        old.symlink_to(LAUNCHER)
        for command in ([LAUNCHER, 'speak'], [old]):
            with self.subTest(command=command):
                result = self.run_command(*command, '--help')
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn('gruve speak', result.stdout)

    def test_discovery_and_worker_processes_find_their_code(self):
        # A failure here would otherwise be hidden behind the cached list of voices.
        (self.root / 'bnuuy-voice').mkdir()
        (self.root / 'bnuuy-voice/xai-voices.json').write_text(json.dumps(
            {'fetched_at': time.time(), 'voices': [{'voice_id': 'fixture', 'name': 'Fixture'}]}))
        fake = self.root / 'voices'
        fake.write_text('#!/bin/sh\nexit 0\n')
        fake.chmod(0o755)
        self.environment['BNUUY_TTS_BIN'] = str(fake)
        result = self.run_command(LAUNCHER, 'speak', '_discover')
        self.assertEqual(json.loads(result.stdout), [{'id': 'xai:fixture', 'name': 'xAI · Fixture'}], result.stderr)
        # No sign-in exists here, so the worker must fail on that and not on an import.
        (self.root / 'text').write_text('hello')
        player = self.root / 'mpv'  # The real one takes long to start on a busy machine.
        player.write_text('#!/bin/sh\ncat > /dev/null\n')
        player.chmod(0o755)
        self.environment |= {'XDG_DATA_HOME': str(self.root), 'XDG_CONFIG_HOME': str(self.root),
                             'PATH': f"{self.root}{os.pathsep}{os.environ['PATH']}"}
        result = self.run_command(LAUNCHER, 'speak', '_worker', 'fixture', str(self.root))
        self.assertIn('Not enrolled', result.stderr)


if __name__ == '__main__':
    unittest.main()
