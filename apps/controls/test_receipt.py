"""A number acknowledges a hand-off. Completion and cancellation are separate events."""
from concurrent.futures import ThreadPoolExecutor
import json
from pathlib import Path
import socket
import tempfile
from threading import Event
from unittest import TestCase

try:
    import PySide6
except ImportError:
    from unittest import SkipTest
    raise SkipTest("PySide6 is optional")

from .devices import submit_event


class ReceiptTests(TestCase):
    def setUp(self):
        self.path = Path(self.enterContext(tempfile.TemporaryDirectory())) / "converse.sock"
        self.server = self.enterContext(socket.socket(socket.AF_UNIX))
        self.server.settimeout(3)
        self.server.bind(str(self.path))
        self.server.listen(2)
        self.pool = self.enterContext(ThreadPoolExecutor(max_workers=1))
        self.received = []
        self.finish = Event()
        self.addCleanup(self.finish.set)

    def handle(self, response=None):
        with self.server.accept()[0] as connection:
            with connection.makefile("rb") as stream:
                self.received.append(json.loads(stream.readline()))
            if response:
                connection.sendall(json.dumps(response).encode()+b"\n")
                self.finish.wait(5)

    def test_accepted_before_the_order_finishes(self):
        worker = self.pool.submit(self.handle, {"seq": 42, "v": 1})
        self.assertEqual(submit_event(self.path, "say hi"), 42)
        self.assertFalse(worker.done())
        self.assertEqual(self.received, [{"event": {"type": "typed", "text": "say hi"}}])

    def test_no_retry_after_a_lost_receipt(self):
        worker = self.pool.submit(self.handle)
        with self.assertRaisesRegex(RuntimeError, "may be running"):
            submit_event(self.path, "say hi")
        worker.result(timeout=3)
        self.server.setblocking(False)
        with self.assertRaises(BlockingIOError):
            self.server.accept()
        self.assertEqual(len(self.received), 1)

    def test_refusal_is_distinct_from_lost_receipt(self):
        self.pool.submit(self.handle, {"v": 1, "error": "busy"})
        with self.assertRaisesRegex(RuntimeError, "declined. busy"):
            submit_event(self.path, "say hi")
