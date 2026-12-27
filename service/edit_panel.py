"""A disposable X11 view of one editor, with no transcript on the command line."""
import asyncio
import contextlib
import json
from dataclasses import asdict

from ..core.process import refuse_in_test
from ..shape.luna.draft import MAX_TEXT
from ..transcribe.dictation.preview import OVERLAY


class Panel:
    """One in-flight page and one replaceable page. Never hold up the recorder."""

    def __init__(self, preview, *, program=OVERLAY):
        self.preview = preview
        self.program = program
        self.ready = asyncio.Event()
        self.latest = None
        self.worker = None
        self.sent = 0
        self.first = None
        self.revision = None
        self.speech = self.seen = ""
        self.drawn = None
        self.last = None
        self.failed = self.ending = self.stopped = False

    def displayed(self, frame):
        if self.failed or self.stopped or self.revision is not frame.previous:
            return ""
        return self.seen

    def show(self, frame, reading, pending=0, *, final=False):
        if self.stopped or self.failed or self.ending:
            return
        if len(frame.text) > MAX_TEXT:
            self.failed = True
            self.dismiss()
            return
        current = (frame, reading, pending, final)
        if self.last and self.last[0] is frame and self.last[1:] == current[1:]:
            return
        self.last = current
        if frame.previous is not self.revision:
            self.first = None
            self.seen = ""
            self.drawn = None
            self.revision = frame.previous
        self.speech = frame.raw
        self.ending = final
        self.latest = dict(text=frame.text, active=not final, preview=self.preview,
                           pending=pending, mark=asdict(frame.mark) if frame.mark else None, **asdict(reading))
        self.ready.set()
        if self.worker is None:
            self.worker = asyncio.create_task(self.run())

    def dismiss(self):
        if not self.stopped:
            self.stopped = True
            if self.worker and not self.worker.done():
                self.worker.cancel()

    async def write(self, process):
        while True:
            await self.ready.wait()
            self.ready.clear()
            page, self.latest = self.latest, None
            data = (json.dumps(page, ensure_ascii=False) + "\n").encode()
            if len(data) > 524288:
                raise ValueError
            self.sent += 1
            if page["mark"] and self.first is None:
                self.first = self.sent
            process.stdin.write(data)
            async with asyncio.timeout(2):
                await process.stdin.drain()
            if not page["active"]:
                process.stdin.close()
                async with asyncio.timeout(5):
                    await process.wait()
                return

    async def receipts(self, process):
        while line := await process.stdout.readline():
            number = int(line)
            if self.first and self.first <= number <= self.sent and not self.seen:
                # An earlier page of this same edit is enough. Do not
                # reinterpret speech that arrived before the receipt.
                self.seen = self.speech
                self.drawn = asyncio.get_running_loop().time()

    async def run(self):
        process = None
        tasks = []
        try:
            refuse_in_test(self.program)
            process = await asyncio.create_subprocess_exec(
                self.program, "edit", "-", "--receipts", start_new_session=True,
                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL, limit=128)
            tasks = [asyncio.create_task(self.write(process)), asyncio.create_task(self.receipts(process))]
            done, _ = await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
            for task in done:
                task.result()
            if not self.ending or process.returncode:
                self.failed = True
        except (OSError, RuntimeError, ValueError, TimeoutError):
            self.failed = True
        finally:
            self.seen = self.speech = ""
            self.latest = self.revision = self.last = None
            for task in tasks:
                task.cancel()
            if process is not None:
                if process.returncode is None:
                    with contextlib.suppress(ProcessLookupError):
                        process.kill()
                await process.wait()
            await asyncio.gather(*tasks, return_exceptions=True)
