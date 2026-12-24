import os
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from . import desktop
from ..core.process import Started, birth

# Like xclip: leaves a copy of itself that holds the text, and says who that is.
XCLIP = """#!/bin/sh
text=$(cat)
sleep 60 >/dev/null 2>&1 &
echo "$! $text $*" > "$NOTE"
"""


class ClipboardTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.note = Path(directory.name)/'note'
        program = Path(directory.name)/'xclip'
        program.write_text(XCLIP)
        program.chmod(0o755)
        environment = patch.dict(os.environ, PATH=f"{directory.name}:{os.environ['PATH']}", NOTE=str(self.note))
        environment.start()
        self.addCleanup(environment.stop)

    def test_the_text_outlives_the_route_that_pasted_it(self):
        route = subprocess.Popen([sys.executable, '-c', 'import time; from gruve.deliver import desktop; '
                                  'desktop.copy_clipboard("the end"); print("copied", flush=True); time.sleep(60)'],
                                 stdout=subprocess.PIPE, text=True, start_new_session=True)
        with route:
            self.assertEqual(route.stdout.readline(), 'copied\n')
            holder, text = self.note.read_text().split(maxsplit=1)
            self.addCleanup(Started(int(holder)).send, signal.SIGKILL)
            Started(route.pid).send_group(signal.SIGKILL)  # How `gruve listen` ends a route.
        self.assertEqual(text, 'the end -selection clipboard\n')
        self.assertIsNotNone(birth(int(holder)))  # Still there.
        self.assertNotIn(Path(f'/proc/{holder}/stat').read_text().rpartition(')')[2].split()[0], 'ZX')

    def test_says_what_to_install(self):
        with patch.dict(os.environ, PATH='/nowhere'), self.assertRaisesRegex(RuntimeError, 'install xclip'):
            desktop.copy_clipboard('text')


if __name__ == '__main__':
    unittest.main()
