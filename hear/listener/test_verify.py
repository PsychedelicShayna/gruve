"""Checks for verify.py's verdicts, with a fake listener that says the clip's own name."""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

VERIFY = Path(__file__).with_name('verify.py')
LISTENER = '''#!/bin/sh
case "$2" in
  *crash*) exit 3 ;;
  */local/*) printf '{"text": "%s", "label": "speech"}\\n' "$(basename "$2" .wav)" ;;
esac
'''


class LocalRecordingTests(unittest.TestCase):
    def verdicts(self, clips, suffix=''):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            for name, text in clips.items():
                clip = base / 'local' / name
                clip.parent.mkdir(parents=True, exist_ok=True)
                clip.touch()
                if text:
                    clip.with_suffix('.txt').write_text(text)
            listener = base / 'listener'
            listener.write_text(LISTENER)
            listener.chmod(0o755)
            environment = {**os.environ, 'GRUVE_LISTENER_MODELS': directory, 'GRUVE_LISTENER_RECORDINGS': f'{base}/local{suffix}'}
            result = subprocess.run([sys.executable, str(VERIFY), str(listener)], env=environment,
                                    capture_output=True, text=True)
        lines = [line.split() for line in result.stdout.splitlines() if line.startswith('local')]
        return {line[0]: line[1].split('m')[1].split('\033')[0] for line in lines}

    def test_every_recording_gets_a_verdict(self):
        clips = {
            'known/hello.wav': 'Hello.', 'known/other.wav': 'Something else.', 'known/untold.wav': None,
            'hard/quiet.wav': 'Quiet.', 'hard/crash.wav': 'Crash.', 'hard/start-stop.wav': None,
            'negative/music.wav': None, 'negative/crash.wav': None, 'misc/hello.wav': 'Hello.',
        }
        expected = {
            'local/known/hello.wav': 'PASS', 'local/known/other.wav': 'FAIL', 'local/known/untold.wav': 'SKIP',
            'local/hard/quiet.wav': 'PASS', 'local/hard/crash.wav': 'FAIL', 'local/hard/start-stop.wav': 'FAIL',
            'local/negative/music.wav': 'FAIL', 'local/negative/crash.wav': 'FAIL', 'local/misc/hello.wav': 'FAIL',
        }
        self.assertEqual(self.verdicts(clips), expected)
        self.assertEqual(self.verdicts(clips, suffix='/'), expected)


if __name__ == '__main__':
    unittest.main()
