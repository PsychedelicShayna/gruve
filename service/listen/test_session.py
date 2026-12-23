"""Starting and stopping the listener. Every external program is a stand-in, so nothing plays or listens."""
import fcntl
import io
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

from . import routes, session
from ...core.process import Started, remember
from ...hear import stuck


def setUpModule():  # Also without core/python/run_tests.py: no microphone, and none of the user's own programs.
    test = patch.dict(os.environ, GRUVE_TEST='1')
    test.start()
    unittest.addModuleCleanup(test.stop)


class CueTests(unittest.TestCase):
    def played(self, path):
        config = {'sounds': {'start': str(path), 'player': 'mpv', 'player_args': ['--quiet']}}
        with patch('shutil.which', return_value='/usr/bin/mpv'), patch('subprocess.Popen') as popen:
            session.play_sound(config, 'start')
        return [call.args[0] for call in popen.call_args_list]

    def test_plays_the_configured_file_and_is_silent_without_one(self):
        with tempfile.TemporaryDirectory() as directory:
            sound = Path(directory) / 'ding.ogg'
            self.assertEqual(self.played(sound), [])
            self.assertEqual(self.played(''), [])
            sound.touch()
            self.assertEqual(self.played(sound), [['mpv', '--quiet', str(sound)]])


LISTENER = '''
import pathlib, signal, sys, time
kind, directory = sys.argv[1], pathlib.Path(sys.argv[2])
stopped = []
signal.signal(signal.SIGTERM, lambda *_: stopped.append(1))
(directory / 'ready').touch()
while not stopped:
    time.sleep(.01)
end = time.monotonic() + (4 if kind == 'working' else 30)
while time.monotonic() < end:
    if kind == 'stuck':
        time.sleep(.1)
(directory / 'finished').touch()
'''


class StopTests(unittest.TestCase):
    def stop(self, kind, stall, limit):
        """Stop a stand-in for the listener; says whether it could finish, and how long that took."""
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            listener = subprocess.Popen([sys.executable, '-c', LISTENER, kind, directory], start_new_session=True)
            reaper = threading.Thread(target=listener.wait)  # A zombie would still look alive.
            reaper.start()
            try:
                while not (base / 'ready').exists() and listener.returncode is None:
                    time.sleep(.01)
                session.write_process(base / 'listener.pid', Started(listener.pid))
                config = {'daemon': {'pid_file': f'{base}/listener.pid', 'route_pid_file': f'{base}/route.pid',
                                     'state_file': f'{base}/state.toml', 'socket': f'{base}/socket'}}
                started = time.monotonic()
                with patch.multiple(stuck, STALL=stall, LIMIT=limit):
                    self.assertTrue(session.stop(config, sound=False))
                took = time.monotonic() - started
                reaper.join(5)
                self.assertIsNotNone(listener.returncode)
                return (base / 'finished').exists(), took
            finally:
                if listener.returncode is None:
                    listener.kill()

    def test_waits_while_the_listener_is_working(self):
        finished, took = self.stop('working', 2, 60)
        self.assertTrue(finished)
        self.assertGreater(took, 3)

    def test_ends_a_listener_that_is_stuck_or_never_finishes(self):
        for kind, stall, limit in ('stuck', 2, 60), ('endless', 60, 1):
            with self.subTest(kind):
                finished, took = self.stop(kind, stall, limit)
                self.assertFalse(finished)
                self.assertLess(took, 10)


ROUTE = '''
import pathlib, socket, sys, time
directory, seconds = pathlib.Path(sys.argv[1]), float(sys.argv[2])
server = socket.socket(socket.AF_UNIX)
server.bind(str(directory / 'socket'))
server.listen(1)
while True:
    connection, _ = server.accept()
    with connection, connection.makefile() as lines:
        for line in lines:
            time.sleep(seconds)
            with (directory / 'handled').open('a') as handled:
                handled.write(line)
'''


class RouteStopTests(unittest.TestCase):
    def stop(self, seconds, limit):
        """Stop a route that has just received two phrases; says what it handled, and the time it took."""
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            route = subprocess.Popen([sys.executable, '-c', ROUTE, directory, str(seconds)], start_new_session=True)
            reaper = threading.Thread(target=route.wait)
            reaper.start()
            try:
                session.wait_for_socket(base / 'socket', route, 10)
                with socket.socket(socket.AF_UNIX) as listener:
                    listener.connect(str(base / 'socket'))
                    listener.sendall(b'one\ntwo\n')
                session.write_process(base / 'route.pid', Started(route.pid))
                config = {'daemon': {'pid_file': f'{base}/listener.pid', 'route_pid_file': f'{base}/route.pid',
                                     'state_file': f'{base}/state.toml', 'socket': f'{base}/socket'}}
                started = time.monotonic()
                with patch.object(session, 'ROUTE_LIMIT', limit):
                    session.stop(config, sound=False)
                took = time.monotonic() - started
                reaper.join(5)
                self.assertIsNotNone(route.returncode)
                handled = base / 'handled'
                return handled.read_text().split() if handled.exists() else [], took
            finally:
                if route.returncode is None:
                    route.kill()

    def test_lets_the_route_finish_what_it_received(self):
        handled, took = self.stop(.5, 60)
        self.assertEqual(handled, ['one', 'two'])
        self.assertLess(took, 20)

    def test_ends_a_route_that_is_stuck(self):
        handled, took = self.stop(60, 1)
        self.assertEqual(handled, [])
        self.assertLess(took, 10)


class SecondStopTests(unittest.TestCase):
    def restart(self, config):
        self.restarted = ['unfinished']
        with patch.object(session, 'load_config', return_value=config), \
                patch.object(session, 'start_now') as start:
            session.main(['--restart'])
        self.restarted = start.mock_calls

    def test_a_stop_leaves_the_files_of_a_newer_session_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            config = {'daemon': {'pid_file': f'{base}/listener.pid', 'route_pid_file': f'{base}/route.pid',
                                 'state_file': f'{base}/state.toml', 'socket': f'{base}/socket'}}
            session.write_state(config, {'daemon_pid': 1})

            def stop_process(pid, **_):
                session.write_state(config, {'daemon_pid': 2})
                (base / 'listener.pid').write_text('2')

            with patch.object(session, 'running', return_value=(0, 1)), \
                    patch.object(session, 'finish_route', return_value=True), \
                    patch.object(session, 'stop_process', stop_process):
                self.assertFalse(session.stop(config, sound=False))
            self.assertEqual((base / 'listener.pid').read_text(), '2')
            self.assertEqual(session.read_state(config), {'daemon_pid': 2})

    def test_the_last_of_a_stop_and_a_restart_counts(self):
        for arguments in ['--stop', '--restart'], ['--restart', '--stop']:
            with self.subTest(arguments), tempfile.TemporaryDirectory() as directory, redirect_stdout(io.StringIO()):
                config = {'daemon': {'pid_file': f'{directory}/listener.pid', 'route_pid_file': f'{directory}/route.pid',
                                     'state_file': f'{directory}/state.toml', 'socket': f'{directory}/socket'}}
                session.write_state(config, {'daemon_pid': 1})
                waiting, ended = threading.Semaphore(0), threading.Event()

                def stop_process(pid, **_):
                    waiting.release()
                    return ended.wait(10)

                with patch.object(session, 'load_config', return_value=config), patch.object(session, 'running', return_value=(1, 0)), \
                        patch.object(session, 'stop_process', stop_process), patch.object(session, 'start_now', return_value=0) as start:
                    commands = [threading.Thread(target=session.main, args=[[argument]]) for argument in arguments]
                    for command in commands:
                        command.start()
                        self.assertTrue(waiting.acquire(timeout=10))
                    ended.set()  # Either may be the first to notice.
                    for command in commands:
                        command.join(10)
                self.assertEqual(start.call_count, arguments[-1] == '--restart')

    def test_ends_everything_at_once_but_not_on_a_bouncing_or_held_key(self):
        said = io.StringIO()
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(said), redirect_stderr(said), \
                patch.object(session, 'PRESS_GAP', 1.5), patch.dict(os.environ, GRUVE_LISTENER_HOME=directory):
            base = Path(directory)
            started = []
            for script, *arguments in (LISTENER, 'endless', directory), (ROUTE, directory, '60'):
                process = subprocess.Popen([sys.executable, '-c', script, *arguments], start_new_session=True)
                self.addCleanup(process.wait)
                self.addCleanup(process.kill)
                threading.Thread(target=process.wait).start()
                started.append(process)
            listener, route = started
            session.wait_for_socket(base / 'socket', route, 10)
            while not (base / 'ready').exists() and listener.returncode is None:
                time.sleep(.01)
            session.write_process(base / 'listener.pid', Started(listener.pid))
            session.write_process(base / 'route.pid', Started(route.pid))
            config = {'daemon': {'pid_file': f'{base}/listener.pid', 'route_pid_file': f'{base}/route.pid',
                                 'state_file': f'{base}/state.toml', 'socket': f'{base}/socket'}}
            session.write_state(config, {'daemon_pid': listener.pid, 'route_pid': route.pid, 'muted': False})
            first = threading.Thread(target=session.stop, args=[config], kwargs={'sound': False, 'pressed': True})
            restart = threading.Thread(target=self.restart, args=[config])
            first.start()
            restart.start()
            while 'stop_pressed' not in session.read_state(config):
                time.sleep(.01)
            for _ in range(8):  # Longer than the gap in all.
                session.stop(config, sound=False, pressed=True)
                time.sleep(.25)
            self.assertIsNone(listener.returncode)
            said.seek(0)
            said.truncate()
            session.status(config)
            self.assertIn('--stop again ends it now', said.getvalue())
            self.assertNotIn('may be missing', said.getvalue())

            time.sleep(1.6)
            session.stop(config, sound=False, pressed=True)
            first.join(5)
            restart.join(5)
            self.assertFalse(first.is_alive() or restart.is_alive())
            self.assertEqual(self.restarted, [])
            self.assertIn('the end may be missing', said.getvalue())
            self.assertFalse((base / 'finished').exists())
            for process in started:
                process.wait(5)


TALKER = f'''#!{sys.executable}
import signal, socket, sys
signal.signal(signal.SIGTERM, lambda *_: sys.exit())
listener = socket.socket(socket.AF_UNIX)
listener.connect(sys.argv[sys.argv.index('--output') + 1].removeprefix('unix:'))
listener.sendall(b\'{{"text": "hello there", "label": "speech"}}\\n{{"text": "", "label": "noise"}}\\n\')
signal.pause()
'''


def alive(pid):
    try:
        return Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()[0] != 'Z'
    except (FileNotFoundError, ProcessLookupError):  # The second when it ends while this reads.
        return False


class SessionTests(unittest.TestCase):
    def test_the_chosen_route_gets_what_is_said(self):
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(io.StringIO()), \
                patch.dict(os.environ, GRUVE_LISTENER_HOME=directory):
            base = Path(directory)
            talker = base / 'talker'
            talker.write_text(TALKER)
            talker.chmod(0o755)
            (base / 'listen.toml').write_text(f'[daemon]\nbinary = "{talker}"\nsource = "stdin"\n')
            routes.set_active_route(next(r for r in routes.discover_routes() if r.route_id == 'dictation'), 'print')
            started, popen = [], subprocess.Popen

            def track(*args, **kwargs):  # Unreaped, they would still look alive after they have ended.
                started.append(popen(*args, **kwargs))
                threading.Thread(target=started[-1].wait, daemon=True).start()
                return started[-1]

            with patch('subprocess.Popen', track):
                try:
                    session.main(['--start'])
                    deadline = time.monotonic() + 10
                    while not (base / 'route.log').read_text() and time.monotonic() < deadline:
                        time.sleep(.01)
                finally:
                    session.main(['--stop'])
            self.assertEqual((base / 'route.log').read_text(), 'hello there\n')
            self.assertEqual([process.wait(5) is not None for process in started], [True, True])

    def test_other_commands_see_a_listener_that_is_still_being_started(self):
        said = io.StringIO()
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(said), \
                patch.dict(os.environ, GRUVE_LISTENER_HOME=directory), patch.object(session, 'START_CHECK', 1.5):
            base = Path(directory)
            talker = base / 'talker'
            talker.write_text(TALKER)
            talker.chmod(0o755)
            (base / 'listen.toml').write_text(f'[daemon]\nbinary = "{talker}"\nsource = "stdin"\n')
            routes.set_active_route(next(r for r in routes.discover_routes() if r.route_id == 'dictation'), 'print')
            started, popen = [], subprocess.Popen

            def track(*args, **kwargs):
                started.append(popen(*args, **kwargs))
                self.addCleanup(started[-1].wait)
                self.addCleanup(started[-1].kill)
                return started[-1]

            with patch('subprocess.Popen', track):
                first = threading.Thread(target=session.main, args=[[]])
                first.start()
                deadline = time.monotonic() + 10
                while len(started) < 2 and time.monotonic() < deadline:
                    time.sleep(.01)
                session.main([])  # The key bounces.
                self.assertIn('being started', said.getvalue())
                self.assertTrue(first.is_alive())
                for process in started:
                    threading.Thread(target=process.wait).start()
                session.main(['--stop'])
                first.join(5)
            self.assertEqual(len(started), 2)
            self.assertIn('stopped the listener', said.getvalue())
            self.assertEqual([process.wait(5) is not None for process in started], [True, True])
            self.assertFalse((base / 'listener.pid').exists() or (base / 'route.pid').exists())

    def test_a_stop_finds_what_an_interrupted_start_has_started(self):
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(io.StringIO()), \
                patch.dict(os.environ, GRUVE_LISTENER_HOME=directory):
            base = Path(directory)
            talker = base / 'talker'
            talker.write_text(TALKER)
            talker.chmod(0o755)
            (base / 'listen.toml').write_text(f'[daemon]\nbinary = "{talker}"\nsource = "stdin"\n')
            routes.set_active_route(next(r for r in routes.discover_routes() if r.route_id == 'dictation'), 'print')
            with subprocess.Popen([sys.executable, '-m', 'gruve.service.listen', '--start'], stdout=subprocess.DEVNULL) as start:
                while not (base / 'listener.pid').exists() and start.poll() is None:
                    time.sleep(.005)
                start.terminate()
            self.assertEqual(start.returncode, -15)
            pids = [int((base / name).read_text().split()[0]) for name in ('listener.pid', 'route.pid')]
            self.assertTrue(all(map(alive, pids)))
            session.main(['--stop'])
            self.assertFalse(any(map(alive, pids)))

    def test_a_start_leaves_a_route_alone_that_is_still_finishing(self):
        said = io.StringIO()
        with tempfile.TemporaryDirectory() as directory, redirect_stdout(said), \
                patch.dict(os.environ, GRUVE_LISTENER_HOME=directory), \
                patch.object(routes, 'route_command', side_effect=AssertionError('it starts a new one')), \
                subprocess.Popen(['sleep', '60'], start_new_session=True) as route:
            self.addCleanup(route.kill)
            config = {'daemon': {'pid_file': f'{directory}/listener.pid', 'route_pid_file': f'{directory}/route.pid',
                                 'state_file': f'{directory}/state.toml', 'binary': shutil.which('false'), 'source': 'stdin'}}
            session.write_process(Path(directory) / 'route.pid', Started(route.pid))
            session.write_state(config, {'daemon_pid': 1, 'route_pid': route.pid})
            try:
                with session.locked(config, '.finishing', fcntl.LOCK_SH):  # As a stop or restart does.
                    self.assertEqual(session.start(config), 0)
                self.assertIsNone(route.poll())
            finally:
                route.kill()
            self.assertIn('finishing', said.getvalue())

    def test_a_listener_that_cannot_start_leaves_no_route_behind(self):
        for binary, error in (('missing', FileNotFoundError), ('false', RuntimeError)):  # The second ends at once.
            with self.subTest(binary):
                self.leaves_no_route_behind(binary, error)

    def leaves_no_route_behind(self, binary, error):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, GRUVE_LISTENER_HOME=directory):
            base = Path(directory)
            (base / 'false').symlink_to(shutil.which('false'))
            (base / 'listen.toml').write_text(f'[daemon]\nbinary = "{base / binary}"\nsource = "stdin"\n')
            routes.set_active_route(next(r for r in routes.discover_routes() if r.route_id == 'dictation'), 'print')
            started, popen = [], subprocess.Popen

            def track(*args, **kwargs):
                started.append(popen(*args, **kwargs))
                return started[-1]

            with patch('subprocess.Popen', track), self.assertRaises(error):
                session.main(['--start'])
            self.assertTrue(started)
            self.assertTrue(all(process.returncode is not None for process in started))
            self.assertFalse((base / 'listener.pid').exists())

    def test_ending_a_route_ends_what_it_has_started(self):
        for helper in ('sleep 60', 'trap "" TERM; echo ready; while :; do sleep .1; done'):  # The second ignores the request.
            with self.subTest(helper):
                script = ('import subprocess, sys; helper = subprocess.Popen(["sh", "-c", "echo; " + sys.argv[1]], stdout=subprocess.PIPE); '
                          'helper.stdout.read(1 if "trap" not in sys.argv[1] else 7); print(helper.pid, flush=True); sys.stdin.read()')
                with subprocess.Popen([sys.executable, '-c', script, helper], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      text=True, start_new_session=True) as route:
                    pid = int(route.stdout.readline())
                    session.stop_child(remember(route), group=True)
                    self.assertIsNotNone(route.returncode)
                    deadline = time.monotonic() + 1
                    while alive(pid) and time.monotonic() < deadline:
                        time.sleep(.01)
                    self.assertFalse(alive(pid))


if __name__ == '__main__':
    unittest.main()
