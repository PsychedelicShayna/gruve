import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LAUNCHER = Path(__file__).resolve().parents[1] / 'bin/bnuuy-voice'


class LauncherTests(unittest.TestCase):
    def test_finds_the_sign_in_package_in_every_layout(self):
        for name, stt in {
            'repository': 'engines/stt',
            'standalone': 'engines/bnuuy-stt',
            'bundle': 'engines/dispatch/source/bnuuy-stt',
        }.items():
            with self.subTest(layout=name), tempfile.TemporaryDirectory() as directory:
                base = Path(directory).resolve()
                launcher = base / 'engines/dispatch/bin/bnuuy-voice'
                package = base / 'engines/dispatch/bnuuy_voice'
                expected = base / stt / 'bnuuy_stt'
                for folder in (launcher.parent, package, expected):
                    folder.mkdir(parents=True)
                shutil.copy2(LAUNCHER, launcher)
                (expected / '__init__.py').touch()
                (package / '__init__.py').touch()
                (package / '__main__.py').write_text('import bnuuy_stt; print(bnuuy_stt.__file__)')
                environment = {key: value for key, value in os.environ.items() if key != 'PYTHONPATH'}
                result = subprocess.run([sys.executable, str(launcher)], env=environment, cwd=base,
                                        capture_output=True, text=True)
                self.assertEqual(result.stdout.strip(), str(expected / '__init__.py'), result.stderr)


if __name__ == '__main__':
    unittest.main()
