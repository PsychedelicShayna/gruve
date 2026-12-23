"""Checks for the Python scripts. Every external program is a fake, so nothing plays or listens."""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path[:0] = [str(ROOT), str(ROOT / 'recipes')]

import i3eva  # noqa: E402
import tts_clipboard  # noqa: E402

FAKE = '''#!/bin/sh
name=$(basename "$0")
echo "$name $*" >> "$CALLS"
case "$name $1" in
  "systemctl --user") echo active ;;
  "bnuuy-tts voices") echo "af_sarah" ;;
  "xclip-all.sh ") cat >> "$CALLS"; echo >> "$CALLS" ;;
esac
'''


class ClipboardSpeechTests(unittest.TestCase):
    def test_speaks_through_the_bnuuy_tts_service_and_command(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            calls = home / 'calls'
            tts, clip = home / '.local/bin/bnuuy-tts', home / '.grok/bin/xclip-all.sh'
            for program in (tts, clip, home / 'bin/systemctl', home / 'bin/xclip'):
                program.parent.mkdir(parents=True, exist_ok=True)
                program.write_text(FAKE)
                program.chmod(0o755)
            environment = {'PATH': f'{home}/bin:{os.environ["PATH"]}', 'CALLS': str(calls)}
            started = []
            popen = subprocess.Popen

            def track(argv, *args, **kwargs):
                process = popen(argv, *args, **kwargs)
                started.append(process)
                return process

            with patch.dict(os.environ, environment), patch.object(tts_clipboard, 'BNUUY', tts), \
                    patch.object(tts_clipboard, 'XCLIP_ALL', clip), patch('subprocess.Popen', track):
                tts_clipboard.speak(' hello there ')
                started[-1].wait(timeout=10)
            self.assertEqual(calls.read_text().splitlines(), [
                'systemctl --user is-active bnuuy-tts.service',
                'bnuuy-tts status', 'bnuuy-tts sockets', 'bnuuy-tts voices',
                'xclip-all.sh ', 'hello there',
                'bnuuy-tts toggle-primary',
            ])


class CueTests(unittest.TestCase):
    def played(self, path):
        config = {'sounds': {'start': str(path), 'player': 'mpv', 'player_args': ['--quiet']}}
        with patch('shutil.which', return_value='/usr/bin/mpv'), patch('subprocess.Popen') as popen:
            i3eva.play_sound(config, 'start')
        return [call.args[0] for call in popen.call_args_list]

    def test_plays_the_configured_file_and_is_silent_without_one(self):
        with tempfile.TemporaryDirectory() as directory:
            sound = Path(directory) / 'ding.ogg'
            self.assertEqual(self.played(sound), [])
            self.assertEqual(self.played(''), [])
            sound.touch()
            self.assertEqual(self.played(sound), [['mpv', '--quiet', str(sound)]])


class DefaultConfigTests(unittest.TestCase):
    def test_embedded_defaults_match_the_files(self):
        self.assertEqual(i3eva.DEFAULT_CONFIG_TOML, (ROOT / 'i3eva.toml').read_text())
        printed = subprocess.run([sys.executable, str(ROOT / 'recipes/socket_model.py'), '--print-default-config'],
                                 capture_output=True, text=True, check=True).stdout
        self.assertEqual(printed, (ROOT / 'recipes/eva-models.toml').read_text())


if __name__ == '__main__':
    unittest.main()
