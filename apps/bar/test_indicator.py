"""Persistent bar stays read-only across missing and restarted control sockets,
and its clicks act on the filesystem configuration."""
import json
import select
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class BarTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.runtime = Path(temp.name)
        self.proc = subprocess.Popen([sys.executable, '-m', 'gruve.service', '--runtime', str(self.runtime),
                                      '--config', str(self.runtime/'home/config.toml'), 'bar'],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

        def stop():
            self.proc.terminate()
            self.proc.communicate(timeout=5)
        self.addCleanup(stop)

    def next_block(self):
        ready, _, _ = select.select([self.proc.stdout], [], [], 5)
        self.assertTrue(ready, 'bar did not publish an update')
        line = self.proc.stdout.readline()
        self.assertTrue(line, 'bar exited instead of remaining subscribed')
        return json.loads(line)['full_text']

    def connect(self, state):
        server = socket.socket(socket.AF_UNIX)
        server.settimeout(5)
        server.bind(str(self.runtime/'control.sock'))
        server.listen(1)
        connection, _ = server.accept()
        connection.settimeout(3)
        with connection.makefile('r') as stream:
            self.assertEqual(json.loads(stream.readline()), {'command': 'subscribe'})
        connection.sendall((json.dumps({'state': state, 'engine': 'fixture', 'pipeline': 'idle',
                                        'error': None, 'usage': None})+'\n').encode())
        return server, connection

    def test_offline_boot_and_controller_restart_reconnect_read_only(self):
        self.assertTrue(self.next_block().startswith('STT offline'))
        listener, peer = self.connect('first')
        self.assertIn('first', self.next_block())
        peer.close()
        listener.close()
        (self.runtime/'control.sock').unlink()
        self.assertTrue(self.next_block().startswith('STT offline'))
        listener, peer = self.connect('second')
        try:
            self.assertIn('second', self.next_block())
            self.assertIsNone(self.proc.poll())
        finally:
            peer.close()
            listener.close()

    def test_right_click_cycles_input_method(self):
        self.assertEqual(self.next_block(), 'STT offline | ctrl-shift-v | raw')
        self.proc.stdin.write('{"name":"gruve","button":3}\n')
        self.proc.stdin.flush()
        self.assertEqual(self.next_block(), 'STT offline | ctrl-v | raw')
        self.assertEqual((self.runtime/'home/active-input-method').readlink(), Path('input-methods/ctrl-v'))


if __name__ == '__main__':
    unittest.main()
