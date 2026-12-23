import json
import os
import socket
import tempfile
import threading
import unittest
from pathlib import Path

from .control import peer, request


class ControlTest(unittest.TestCase):
    def serve(self, *lines):
        """A service that notes one command per connection and answers with the next line, or not at all."""
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        runtime, self.received = Path(directory.name), []
        server = socket.socket(socket.AF_UNIX)
        self.addCleanup(server.close)
        server.bind(str(runtime/'control.sock'))
        server.listen()

        def answer():
            for line in lines:
                with server.accept()[0] as client, client.makefile('r') as stream:
                    self.received.append((json.loads(stream.readline()), peer(client)))
                    if line is None:
                        stream.readline()  # Until the client gives up.
                    else:
                        client.sendall(line)

        thread = threading.Thread(target=answer)
        thread.start()
        self.addCleanup(thread.join)
        return runtime

    def test_result_error_and_who_is_asking(self):
        runtime = self.serve(b'{"ok":true,"result":{"state":"idle"}}\n', b'{"ok":false,"error":"busy"}\n')
        self.assertEqual(request(runtime, {'command': 'status'}), {'state': 'idle'})
        with self.assertRaisesRegex(RuntimeError, 'busy'):
            request(runtime, {'command': 'start'})
        me = os.getpid(), os.getuid()
        self.assertEqual(self.received, [({'command': 'status'}, me), ({'command': 'start'}, me)])

    def test_an_answer_that_takes_too_long(self):
        with self.assertRaises(TimeoutError):
            request(self.serve(None), {'command': 'engines'}, reply=.1)


if __name__ == '__main__':
    unittest.main()
