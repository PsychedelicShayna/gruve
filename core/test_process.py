"""Which processes a signal can reach. Nothing here sends a real one: both ways to do so are replaced by recorders."""
import asyncio
import os
import re
import signal
import subprocess
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import MagicMock, patch

from . import process
from ..service import controller
from ..service.listen import session

ROOT = Path(__file__).resolve().parents[1]


class SignalTests(unittest.TestCase):
    def setUp(self):
        self.group = self.enterContext(patch('os.killpg'))
        self.one = self.enterContext(patch('signal.pidfd_send_signal'))
        self.kill = self.enterContext(patch('os.kill'))

    def sleeper(self):
        sleeper = subprocess.Popen(['cat'], start_new_session=True, stdin=subprocess.PIPE)
        self.addCleanup(sleeper.wait)
        self.addCleanup(sleeper.stdin.close)  # `cat` then ends by itself: nothing here can signal it.
        return process.remember(sleeper)

    def nothing_sent(self):
        for way in self.group, self.one, self.kill:
            way.assert_not_called()

    def test_refuses_everything_that_is_not_one_process(self):
        for pid in 1, 0, -1, -4000, True, '4000', 4000.0, None, MagicMock().pid:
            with self.subTest(pid), self.assertRaisesRegex(ValueError, 'not the number of a process'):
                process.Started(pid)
        with self.assertRaises(ValueError):
            process.remember(MagicMock())
        self.nothing_sent()

    def test_programs_that_are_only_stand_ins_get_no_signal(self):
        """Without GRUVE_TEST, such a test once ended every process of the user."""
        with TemporaryDirectory() as folder, patch.dict(os.environ, GRUVE_LISTENER_HOME=folder), \
                patch('subprocess.Popen') as popen, patch('asyncio.create_subprocess_exec') as execute, \
                patch.object(session, 'refuse_in_test'), patch.object(controller, 'refuse_in_test'):
            with self.assertRaisesRegex(ValueError, 'not the number of a process'):
                session.start({'daemon': {'binary': '/bin/false', 'source': 'stdin'}})
            popen.assert_called_once()
            engines = {'own': {'protocol': 'process', 'argv': ['/bin/false', '{socket}']}}
            service = controller.Controller({'engines': engines}, *(Path(folder, name) for name in ('run', 'state', 'config')))
            service.state['engine'] = 'own'
            for started in service.spawn(), process.run(['true'], ''):
                with self.assertRaisesRegex(ValueError, 'not the number of a process'):
                    asyncio.run(started)
            self.assertEqual(execute.call_count, 2)
        self.nothing_sent()

    def test_refuses_this_process_and_its_group(self):
        own = self.sleeper().started
        with patch('os.getpid', return_value=own.pid), self.assertRaisesRegex(ValueError, 'itself'):
            own.send(signal.SIGTERM)
        with patch('os.getpgrp', return_value=own.pid), self.assertRaisesRegex(ValueError, 'our own'):
            own.send_group(signal.SIGTERM)
        self.nothing_sent()

    def test_reaches_the_process_that_was_started_and_not_a_later_one_with_its_number(self):
        started = self.sleeper().started
        self.assertTrue(started.alive())
        started.send_group(signal.SIGTERM)
        self.group.assert_called_once_with(started.pid, signal.SIGTERM)
        started.send(signal.SIGTERM)
        self.assertEqual(self.one.call_args.args[1], signal.SIGTERM)
        self.group.reset_mock()
        self.one.reset_mock()
        later = process.Started(started.pid, started.born - 1)
        self.assertFalse(later.alive())
        for send in later.send, later.send_group:
            with self.assertRaises(ProcessLookupError):
                send(signal.SIGTERM)
        self.nothing_sent()

    def test_reaches_a_group_whose_leader_has_ended(self):
        ended = process.Started(4_000_000_000, 1)  # Above the largest number that Linux gives.
        ended.send_group(signal.SIGKILL)
        self.group.assert_called_once_with(ended.pid, signal.SIGKILL)
        self.group.side_effect = ProcessLookupError
        for _ in range(2):  # Once it is gone, a later group with its number is not ours.
            with self.assertRaises(ProcessLookupError):
                ended.send_group(0)
        self.assertEqual(self.group.call_count, 2)

    def test_a_group_stays_lost_when_the_process_that_got_its_number_ends(self):
        ours = process.Started(4_000_000_000, 1)
        with patch.object(process, 'birth', side_effect=[2, None]):
            for _ in range(2):
                with self.assertRaises(ProcessLookupError):
                    ours.send_group(signal.SIGTERM)
        self.nothing_sent()

    def test_a_leftover_file_does_not_name_another_program(self):
        started = self.sleeper().started
        file = Path(self.enterContext(TemporaryDirectory())) / 'listener.pid'
        session.write_process(file, started)
        self.assertEqual(session.read_process(file).pid, started.pid)
        for text in f'{started.pid} {started.born - 1}', f'{started.pid}', f'{started.pid} None', '1 1', '0 0', '-1 5', '', 'x y':
            with self.subTest(text):
                file.write_text(text)
                self.assertIsNone(session.read_process(file))


class RuleTests(unittest.TestCase):
    def test_only_the_guard_signals_a_number(self):
        raw = re.compile(r'\bos\.(kill|killpg)\b|from os import .*\bkill|pidfd_send_signal')
        skip = {'archive', 'node_modules', 'target', 'vendor'}
        found = {str(path.relative_to(ROOT)) for path in ROOT.rglob('*.py')
                 if not skip.intersection(path.relative_to(ROOT).parts) and raw.search(path.read_text(errors='replace'))}
        self.assertEqual(found, {'core/process.py', 'core/test_process.py'})

    def test_a_test_is_recognised_without_our_runner(self):
        code = 'from gruve.core import process; import os; print(process.testing(), os.environ.get("GRUVE_TEST"))'
        env = {key: value for key, value in os.environ.items() if key != 'GRUVE_TEST'}
        env['PATH'] = os.pathsep.join(folder for folder in env['PATH'].split(os.pathsep) if folder != str(process.REFUSING))

        def says(*command):
            result = subprocess.run([sys.executable, *command], env=env, capture_output=True, text=True, timeout=60)
            return result.stdout.split() + result.stderr.split()[-1:]
        self.assertEqual(says('-c', code), ['False', 'None'])
        self.assertEqual(says('-c', f'import sys, types; sys.modules["pytest"] = types.ModuleType("pytest"); {code}'), ['True', 'direct'])
        with TemporaryDirectory() as folder:
            recorders = 'pw-record', 'arecord', 'parec'
            code += (f'\nfrom gruve.hear import recorder\nimport shutil, subprocess\nfor name in {recorders}:\n'
                     '    assert shutil.which(name) == str(process.REFUSING / name)  # Before it is started.\n'
                     '    print(subprocess.run([name], capture_output=True, text=True).stderr.strip().replace(" ", "-"))')
            Path(folder, 'example.py').write_text(f'{code}\nimport unittest\nclass T(unittest.TestCase):\n    def test(self): pass\n')
            env['PYTHONPATH'] = os.pathsep.join([folder, env['PYTHONPATH']])
            for mark in 'direct', '1':  # Someone may set it by hand.
                self.assertEqual(says('-m', 'unittest', 'example'), ['True', mark, *['a-test-may-not-record'] * 3, 'OK'])
                env['GRUVE_TEST'] = '1'

    def test_no_test_runs_where_the_real_recorder_could_be_started(self):
        with TemporaryDirectory() as folder, patch.object(process, 'REFUSING', Path(folder)):
            for name in 'arecord', 'pw-record', 'parec':
                Path(folder, name).write_text('#!/bin/sh\n')  # Not executable, as after a careless copy.
            with self.assertRaisesRegex(RuntimeError, 'could record'):
                process.path_in_test('/usr/bin')

    def test_the_test_of_the_runner_does_not_run_without_it(self):
        env = {key: value for key, value in os.environ.items() if key != 'GRUVE_TEST'}
        result = subprocess.run([sys.executable, '-c', 'import gruve.core.test_test_runner'], env=env, capture_output=True, text=True)
        self.assertIn('start it with that', result.stderr)


if __name__ == '__main__':
    unittest.main()
