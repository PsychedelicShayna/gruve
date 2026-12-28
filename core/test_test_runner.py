"""What keeps a test away from the user's own programs, and what finds a program that a test left running.

Nothing here can record: every program is `sleep` or `false`.
"""
import asyncio
from contextlib import redirect_stdout
import io
import os
import pwd
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

if os.environ.get('GRUVE_TEST') != '1':
    raise RuntimeError('this file tests core/python/run_tests.py; start it with that')

from .process import installed, refuse_in_test, without_installed
from ..service.controller import Controller
from ..service.listen import session

CONTAIN = Path(__file__).with_name('python') / 'contain.py'
OWN = Path(pwd.getpwuid(os.getuid()).pw_dir) / '.local/bin'
# Like the listener: a session of its own, so it outlives the program that started it.
LEAVES = 'import subprocess, sys; print(subprocess.Popen(["sleep", "60"], start_new_session=True).pid, flush=True)'


def running(pid):
    try:
        return Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()[0] != 'Z'
    except (FileNotFoundError, ProcessLookupError):  # The second when it ends while this reads.
        return False


class OptionalTests(unittest.TestCase):
    """Use the same named-test launcher as a real job, with no dependency on a particular Qt install."""
    def group(self, name, *tests):
        from .python.run_tests import run_in
        with tempfile.TemporaryDirectory() as folder:
            base = Path(folder)
            (base/'optional.py').write_text('import unittest\nprint("imported")\nraise unittest.SkipTest("Qt is optional")\n')
            (base/'broken.py').write_text('raise ImportError("invalid adapter import")\n')
            (base/'constructor.py').write_text(
                'import unittest\n'
                'class Example(unittest.TestCase):\n'
                '    def __init__(self, name): raise unittest.SkipTest("bad constructor")\n'
                '    def test_one(self): pass\n')
            (base/'present.py').write_text(
                'import unittest\n'
                'class Example(unittest.TestCase):\n'
                '    def test_present(self): print("ran the test")\n'
                '    def test_failure(self): self.fail("deliberate failure")\n')
            with patch.dict(os.environ, PYTHONPATH=folder):
                result, _ = run_in(folder, name, list(tests) or [name])
        return result

    def test_import_skip_is_reported_once_for_the_whole_file_or_the_selected_methods(self):
        for tests in ([], ['optional.Example.test_one', 'optional.Example.test_two']):
            with self.subTest(tests=tests):
                result = self.group('optional', *tests)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.count('imported'), 1)
                self.assertIn('Qt is optional', result.stderr)
                self.assertIn('skipped=1', result.stderr)
        present = self.group('present', 'present.Example.test_present')
        self.assertEqual(present.returncode, 0, present.stderr)
        self.assertIn('ran the test', present.stdout)

    def test_failures_and_constructor_exceptions_still_fail_the_job(self):
        for name, message in [('broken', 'invalid adapter import'), ('present', 'deliberate failure'),
                              ('constructor', 'bad constructor')]:
            with self.subTest(name=name):
                result = self.group(name)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(message, result.stderr)

    def test_parallel_report_distinguishes_skipped_files_and_silent_early_exits(self):
        from .python import run_tests
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, PYTHONPATH=folder):
            path = Path(folder)
            # Split one module into two jobs. It should count as one skipped file.
            methods = ''.join(f'    def test_{i}(self): pass\n' for i in range(run_tests.MANY + 1))
            modules = {
                'optional': 'import unittest\nraise unittest.SkipTest("Qt is optional")\n'
                            'class Example(unittest.TestCase):\n' + methods,
                'present': 'import unittest\nclass Example(unittest.TestCase):\n    def test_one(self): pass\n',
                'silent': 'raise SystemExit(0)\n',
                'noisy': 'import sys\nprint("Ran out of memory", file=sys.stderr)\nraise SystemExit(0)\n',
                'empty': '# no tests\n',
            }
            files = []
            for name, source in modules.items():
                target = path/f'{name}.py'
                target.write_text(source)
                files.append((name, target))
            with patch.object(run_tests, 'find', return_value=files), patch.object(sys, 'argv', ['runner', '-j', '2']), \
                    redirect_stdout(io.StringIO()) as output:
                self.assertTrue(run_tests.main())
            report = output.getvalue()
            for name in ('silent', 'noisy', 'empty'):
                self.assertIn('FAIL ' + name, report)
            self.assertIn('ok   present', report)
            self.assertIn('skip optional 1/2', report)
            self.assertIn('skip optional 2/2', report)
            self.assertIn('Qt is optional', report)
            self.assertIn('1 of 5 test files passed, 1 skipped', report)

    def test_direct_invocation_refuses_to_import_tests_without_the_private_runner(self):
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder)/'probe.py').write_text('raise AssertionError("imported the test")\n')
            job = CONTAIN.with_name('run_group.py')
            result = subprocess.run([sys.executable, '-P', job, 'probe', 'probe'], capture_output=True, text=True,
                                    env={'PYTHONPATH': folder}, cwd=folder)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('core/python/run_tests.py', result.stderr)
            self.assertNotIn('imported the test', result.stderr)


class SafeguardTests(unittest.TestCase):
    def test_a_test_gets_nothing_of_the_users(self):
        self.assertEqual(os.environ['GRUVE_TEST'], '1')
        self.assertNotEqual(Path.home(), OWN.parents[1])
        for name in 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_STATE_HOME', 'XDG_CACHE_HOME', 'XDG_RUNTIME_DIR':
            self.assertTrue(Path(os.environ[name]).is_relative_to(Path.home()), name)
        self.assertNotIn('DISPLAY', os.environ)
        for recorder in 'arecord', 'pw-record', 'parec':
            self.assertIn('may not record', subprocess.run([recorder], capture_output=True, text=True).stderr)

    def test_refuses_the_microphone_and_installed_programs(self):
        with self.assertRaisesRegex(RuntimeError, 'microphone'):
            refuse_in_test('/bin/false', source='mic')
        with self.assertRaisesRegex(RuntimeError, 'may not use'):
            installed('gruve-listen', 'gruve-listen', OWN)
        with tempfile.TemporaryDirectory() as folder:
            (Path(folder) / 'link').symlink_to(OWN / 'gruve-listen')
            with self.assertRaisesRegex(RuntimeError, 'may not use'):
                refuse_in_test(Path(folder) / 'link')
        refuse_in_test('/bin/false', source='stdin')

    def test_refuses_an_installed_program_that_is_named_without_its_folder(self):
        with tempfile.TemporaryDirectory() as home:
            folder = Path(home, '.local/bin')
            folder.mkdir(parents=True)
            program = folder / 'gruve-listen'
            program.write_text(f'#!/bin/sh\ntouch {home}/ran\n')
            program.chmod(0o755)
            path = f"{folder}{os.pathsep}{os.environ['PATH']}"
            with patch('pwd.getpwuid', return_value=SimpleNamespace(pw_dir=home)):
                self.assertNotIn(str(folder), without_installed(path))
                self.assertEqual(without_installed('/usr/bin'), '/usr/bin')
                with patch.dict(os.environ, PATH=path, GRUVE_LISTENER_HOME=home), patch('subprocess.Popen') as popen:
                    for command in ['gruve-listen'], [str(program)], ['env', 'A=b', 'gruve-listen']:
                        with self.subTest(command), self.assertRaisesRegex(RuntimeError, 'may not use'):
                            refuse_in_test(*command)
                    with self.assertRaisesRegex(RuntimeError, 'may not use'):
                        session.start({'daemon': {'binary': 'gruve-listen', 'source': 'stdin'}})
                    popen.assert_not_called()
                    service = Controller({'engines': {'own': {'protocol': 'process', 'argv': ['gruve-listen', '{socket}']}}},
                                         Path(home, 'run'), Path(home, 'state'), Path(home, 'config'))
                    service.state['engine'] = 'own'
                    with self.assertRaisesRegex(RuntimeError, 'may not use'):
                        asyncio.run(service.spawn())
                    self.assertIsNone(service.proc)
            self.assertFalse(Path(home, 'ran').exists())
        with self.assertRaisesRegex(RuntimeError, 'microphone'):
            refuse_in_test('/bin/false', '--source', 'mic')
        with tempfile.TemporaryDirectory() as home, patch('pwd.getpwuid', return_value=SimpleNamespace(pw_dir=home)), \
                patch('sys.executable', f'{home}/.local/share/uv/python3'):
            refuse_in_test(sys.executable, '-P', '-m', 'gruve.service.listen')

    def test_the_listener_starts_nothing_with_a_forgotten_setting(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, GRUVE_LISTENER_HOME=folder), \
                patch('subprocess.Popen') as popen:
            for daemon in {'binary': '/bin/false'}, {'source': 'stdin', 'binary': str(OWN / 'gruve-listen')}:
                with self.subTest(daemon), self.assertRaisesRegex(RuntimeError, 'a test may not'):
                    session.start({'daemon': daemon})
            popen.assert_not_called()

    def test_finds_and_ends_a_program_that_was_left_running(self):
        result = subprocess.run([sys.executable, CONTAIN, sys.executable, '-c', LEAVES], capture_output=True, text=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn('still running afterwards', result.stderr)
        self.assertIn('sleep 60', result.stderr)
        self.assertFalse(running(int(result.stdout)))

    def test_ends_them_too_when_it_is_stopped_itself(self):  # As `timeout` does.
        script = LEAVES + '; import time; time.sleep(60)'
        with subprocess.Popen([sys.executable, CONTAIN, sys.executable, '-c', script], stdout=subprocess.PIPE, text=True) as contain:
            left = int(contain.stdout.readline())
            contain.terminate()
            contain.wait(10)
        deadline = time.monotonic() + 5
        while running(left) and time.monotonic() < deadline:
            time.sleep(.01)
        self.assertFalse(running(left))

    def test_clears_away_an_orphan_that_ends_meanwhile(self):
        script = ('import os, subprocess, sys, time\n'
                  'made = subprocess.run([sys.executable, "-c", sys.argv[1]], capture_output=True, text=True).stdout\n'
                  'end = time.monotonic() + 5\n'
                  'while os.path.exists(f"/proc/{int(made)}") and time.monotonic() < end: time.sleep(.01)\n'
                  'raise SystemExit(os.path.exists(f"/proc/{int(made)}"))')
        result = subprocess.run([sys.executable, CONTAIN, sys.executable, '-c', script, LEAVES.replace('60', '0.1')])
        self.assertEqual(result.returncode, 0)

    def test_passes_on_how_the_command_ended(self):
        for code in 0, 3:
            self.assertEqual(subprocess.run([sys.executable, CONTAIN, sys.executable, '-c', f'raise SystemExit({code})']).returncode, code)


if __name__ == '__main__':
    unittest.main()
