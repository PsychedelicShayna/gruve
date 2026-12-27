"""A stalled, hidden or slow overlay does not get to control the recorder."""
import asyncio
from pathlib import Path
import sys
import tempfile
import unittest

from .edit_panel import Panel
from ..shape.luna.draft import Document, Edit
from ..shape.luna.judge import Reading


class Panels(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = Path(temp.name) / "panel"
        self.doc = Document()
        self.raw = "A red box. Luna fix red."
        raw = self.doc.update(self.raw)
        self.frame = self.doc.commit(raw, raw.propose(Edit("change", "Luna fix red.", "red", "blue")))
        self.reading = Reading("Request", .93, .75)

    def panel(self, code):
        self.path.write_text(f"#!{sys.executable}\nimport sys, json, time\n" + code)
        self.path.chmod(0o700)
        display = Panel(False, program=self.path)
        self.addAsyncCleanup(self.stop, display)
        return display

    async def stop(self, display):
        display.dismiss()
        if display.worker:
            await asyncio.gather(display.worker, return_exceptions=True)

    async def test_mark_must_arrive_and_cannot_be_acknowledged_by_an_old_page(self):
        display = self.panel("""
assert sys.argv[1:] == ["edit", "-", "--receipts"]
for i,line in enumerate(sys.stdin,1):
    page = json.loads(line)
    if i == 1:
        assert page["text"] == "A blue box." and page["score"] == .93
    if not page["active"]:
        break
    print(i,flush=True)
""")
        display.show(self.frame, self.reading)
        self.assertFalse(display.displayed(self.frame))
        async with asyncio.timeout(2):
            while not display.displayed(self.frame):
                await asyncio.sleep(.005)
        self.assertEqual(display.displayed(self.frame), self.raw)
        self.assertIsNotNone(display.drawn)
        display.show(self.frame, self.reading)
        await asyncio.sleep(.02)
        self.assertEqual(display.sent, 1)
        frame = self.doc.update(self.raw + " undo")
        self.assertEqual(display.displayed(frame), self.raw)
        other = self.doc.update("A new line.")
        display.show(other, self.reading)
        self.assertFalse(display.displayed(other))
        display.show(other, self.reading, final=True)
        await asyncio.wait_for(display.worker, 2)
        self.assertFalse(display.failed)
        self.assertIsNone(display.revision)

    async def test_exit_or_cover_disables_the_rest_of_the_view(self):
        display = self.panel("sys.stdin.readline()")
        display.show(self.frame, self.reading)
        await asyncio.wait_for(display.worker, 2)
        self.assertTrue(display.failed)
        display.show(self.frame, self.reading)
        self.assertEqual(display.sent, 1)
        self.assertFalse(display.displayed(self.frame))

    async def test_supersession_cancels_the_writer_even_if_the_pipe_is_full(self):
        display = self.panel("time.sleep(30)")
        for _ in range(50):
            display.show(self.frame, self.reading)
        await asyncio.sleep(.1)
        self.assertEqual(display.sent, 1)
        huge = self.doc.update("x"*48000)
        for i in range(10):
            display.show(huge, self.reading, pending=i)
            await asyncio.sleep(.01)
        self.assertLess(display.sent, 10)
        await asyncio.wait_for(self.stop(display), 1)
        self.assertFalse(display.displayed(self.frame))
