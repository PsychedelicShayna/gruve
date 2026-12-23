"""Client response waits follow server operation limits, not a hidden deadline."""
import socket
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest.mock import patch
from ..core.control import request


class ScaledSocket(socket.socket):
    def settimeout(self, seconds):
        # Scale any finite client deadline down; leave blocking mode unchanged.
        super().settimeout(None if seconds is None else .02)


class ClientTest(unittest.TestCase):
    def test_commands_start_without_loading_asyncio(self):
        for command in ('gruve.service', 'gruve.speak.dispatch', 'gruve.service.listen'):  # Each key press starts one.
            with self.subTest(command):
                script = f'import sys, {command}.__main__; sys.exit("asyncio" in sys.modules)'
                self.assertEqual(subprocess.run([sys.executable, '-c', script]).returncode, 0)

    def test_waiting_client_is_interruptible_without_claiming_shutdown(self):
        with tempfile.TemporaryDirectory() as directory, socket.socket(socket.AF_UNIX) as listener:
            runtime = Path(directory)
            listener.bind(str(runtime/'control.sock'))
            listener.listen(1)
            received = threading.Event()

            def server():
                with listener.accept()[0] as peer, peer.makefile('r') as stream:
                    stream.readline()
                    received.set()
                    stream.readline()  # EOF when the interrupted client disconnects.

            worker = threading.Thread(target=server, daemon=True)
            worker.start()
            proc = subprocess.Popen([sys.executable, '-m', 'gruve.service', '--runtime', str(runtime), 'shutdown'],
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                self.assertTrue(received.wait(30))
                for _ in range(100):  # One that comes just before it starts to wait is only seen with the next.
                    proc.send_signal(signal.SIGINT)
                    try:
                        out, err = proc.communicate(timeout=.3)
                        break
                    except subprocess.TimeoutExpired:
                        pass
                self.assertNotEqual(proc.returncode, 0)
                self.assertEqual(out, '')
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.communicate()
                worker.join(2)

    def test_delayed_shutdown_response_outlives_connection_timeout(self):
        with tempfile.TemporaryDirectory() as directory, socket.socket(socket.AF_UNIX) as listener:
            runtime = Path(directory)
            listener.bind(str(runtime/'control.sock'))
            listener.listen(1)

            def server():
                with listener.accept()[0] as peer, peer.makefile('r') as stream:
                    stream.readline()
                    time.sleep(.08)
                    try:
                        peer.sendall(b'{"ok":true,"result":{"state":"idle"}}\n')
                    except BrokenPipeError:
                        pass

            worker = threading.Thread(target=server)
            worker.start()
            try:
                with patch('gruve.core.control.socket.socket', ScaledSocket):
                    self.assertEqual(request(runtime, {'command': 'shutdown'}), {'state': 'idle'})
            finally:
                worker.join(2)


if __name__ == '__main__':
    unittest.main()
