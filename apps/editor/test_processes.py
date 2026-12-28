"""Programs end when they are told to, when their owner goes away and when the application quits."""
import os
import subprocess
import sys
import time
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from .testing import QtCase, needs_sandbox
from PySide6.QtCore import QEvent, QObject
from PySide6.QtWidgets import QApplication

from . import processes, sandbox
from .drive import wait
from .processes import Program, running


def is_alive(number):
    return Path('/proc', str(number)).exists()


def count_processes(mark):
    """How many have this word in their command, except for this one."""
    found = 0
    for folder in Path('/proc').glob('[1-9]*'):
        try:
            found += mark.encode() in (folder / 'cmdline').read_bytes() and folder.name != str(os.getpid())
        except OSError:  # It has just ended.
            pass
    return found


class ProgramTests(QtCase):
    def start(self, *command):
        program = Program(command)
        self.addCleanup(program.end)
        self.heard, self.gone = [], []
        program.heard.connect(self.heard.append)
        program.gone.connect(lambda: self.gone.append(True))
        return program

    def wait_for_the_end(self, *numbers):
        wait(lambda: not running and not any(map(is_alive, numbers)), what='the end')

    def start_slowly(self):
        """What a sandbox does while it is set up: a second process waits for a word from the first."""
        folder = TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        gate, number = Path(folder.name, 'gate'), Path(folder.name, 'number')
        program = self.start('/usr/bin/sh', '-c', f'mkfifo {gate}; cat {gate} & echo $! > {number}; '
                             f'sleep .3; echo ready > {gate}; wait; exec sleep 1000')
        wait(lambda: number.exists() and number.read_text().endswith('\n'))
        other = int(number.read_text())
        self.assertTrue(is_alive(other))

        def open_gate():  # So that nothing stays behind if the test fails.
            if is_alive(other):
                os.close(os.open(gate, os.O_RDWR))
        self.addCleanup(open_gate)
        return program, other

    def test_it_is_spoken_to(self):
        program = self.start('/usr/bin/cat')
        program.say(b'hello')
        wait(lambda: self.heard)
        self.assertEqual((self.heard, self.gone), ([b'hello'], []))

    def test_it_ends_at_once_when_it_has_said_something(self):
        program = self.start('/usr/bin/sh', '-c', 'echo ready; exec sleep 1000')
        wait(lambda: self.heard)
        number, before = program.processId(), time.monotonic()
        program.end()
        program.say(b'too late')
        self.wait_for_the_end(number)
        self.assertLess(time.monotonic() - before, .5)
        self.assertEqual(self.gone, [])  # That is only told when nobody asked for it.

    def test_one_that_is_still_starting_leaves_nothing_behind(self):
        for end in lambda program: program.end(), lambda _: processes.end_all():
            program, other = self.start_slowly()
            number, before = program.processId(), time.monotonic()
            end(program)
            self.wait_for_the_end(number, other)
            self.assertLess(time.monotonic() - before, 1.2)  # It ended with its first word.
            self.assertEqual((self.heard, self.gone), ([], []))

    def test_one_that_never_says_anything_and_does_not_listen(self):
        with patch.object(processes, 'GRACE', 50):
            for end in lambda program: program.end(), lambda _: processes.end_all():
                program = self.start('/usr/bin/sleep', '1000')
                number = program.processId()
                end(program)
                program.end()
                self.wait_for_the_end(number)

    @needs_sandbox
    def test_sandboxes_that_end_while_they_start(self):
        mark = f'TEST_{os.getpid()}'
        command = sandbox.enclose('/usr/bin/cat')
        command[1:1] = ['--setenv', mark, '1']
        programs = [Program(command) for _ in range(20)]
        self.assertGreaterEqual(count_processes(mark), 20)
        for program in programs:
            program.end()
        self.wait_for_the_end()
        wait(lambda: not count_processes(mark), what='the second processes')

    def test_one_that_ends_by_itself_or_never_starts(self):
        for command in (['/usr/bin/true'], ['/nowhere/at/all']):
            with self.subTest(command=command):
                self.start(*command)
                wait(lambda: self.gone)
                self.assertEqual(self.gone, [True])
                self.wait_for_the_end()

    def test_it_ends_with_its_owner(self):
        owner = QObject()
        program = self.start('/usr/bin/cat')
        program.end_with(owner)
        number = program.processId()
        owner.deleteLater()
        del owner
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)
        self.wait_for_the_end(number)

    @needs_sandbox
    def test_nothing_outlives_the_application(self):
        """Whether it quits as it should, leaves its work without a word, or is killed."""
        for ending in 'app.quit()', 'raise SystemExit', 'app.exec()':
            with self.subTest(ending=ending):
                mark = f'TEST_{os.getpid()}'
                code = ('from PySide6.QtCore import QCoreApplication\n'
                        f'from {__package__}.processes import Program\n'
                        f'from {__package__}.sandbox import enclose\n'
                        'app = QCoreApplication([])\n'
                        f'program = Program(enclose("/usr/bin/env", "{mark}=1", "/usr/bin/cat"))\n'
                        'program.say(b"ready")\n'
                        'program.waitForReadyRead(5000)\n'
                        'print("ready", flush=True)\n'
                        f'{ending}\n')
                with subprocess.Popen([sys.executable, '-c', code], text=True,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE) as application:
                    self.assertEqual(application.stdout.readline(), 'ready\n')
                    if ending == 'app.exec()':
                        self.assertGreaterEqual(count_processes(mark), 2)
                        application.kill()
                    self.assertEqual(application.stderr.read(), '')
                wait(lambda: not count_processes(mark), what='the end of the sandbox')


@needs_sandbox
class SandboxTests(QtCase):
    def run_enclosed(self, script, **options):
        command = sandbox.enclose('/usr/bin/sh', '-c', script, **options)
        return subprocess.run(command, capture_output=True, text=True, timeout=30)

    def test_no_home_no_files_and_no_network(self):
        home, here = os.path.expanduser('~'), os.getcwd()
        for script in f'ls {home}', 'ls /home', 'cat /etc/passwd', 'touch /usr/x', f'ls {here}':
            with self.subTest(script=script):
                self.assertNotEqual(self.run_enclosed(script).returncode, 0)
        self.assertEqual(self.run_enclosed('echo $HOME; pwd; ls -A').stdout, '/tmp\n/tmp\n')
        self.assertEqual(self.run_enclosed('grep -c : /proc/net/dev').stdout, '1\n')  # Only the computer itself.
        shown = subprocess.run(sandbox.enclose('/usr/bin/env'), capture_output=True, text=True, timeout=30).stdout
        self.assertEqual(sorted(shown.split()), ['HOME=/tmp', 'LC_ALL=C.UTF-8', 'PATH=/usr/bin', 'PWD=/tmp'])

    def test_libraries_can_only_be_read(self):
        libraries = {'editor': os.path.dirname(sandbox.__file__)}
        self.assertIn('sandbox.py', self.run_enclosed('ls /libraries/editor', libraries=libraries).stdout)
        self.assertNotEqual(self.run_enclosed('touch /libraries/editor/x', libraries=libraries).returncode, 0)

    def test_memory_has_a_limit(self):
        self.assertEqual(self.run_enclosed('ulimit -v', memory=1 << 30).stdout, '1048576\n')


if __name__ == '__main__':
    unittest.main()
