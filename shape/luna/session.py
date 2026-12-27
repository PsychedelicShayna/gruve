"""One coalescing editor per recording, independent of the audio and delivery loops."""
import asyncio
import contextlib
from dataclasses import dataclass

from .client import OpenAI, Unavailable
from .draft import Document, MAX_EDITS, MAX_TEXT, Refused
from .judge import Reading, consider, still_valid


@dataclass(frozen=True)
class Result:
    text: str
    warning: str | None = None


class Session:
    def __init__(self, observe, *, repairs=False, context="", api=None, visible=True, displayed=None):
        self.observe = observe
        self.repairs = repairs
        self.visible = visible
        self.displayed = displayed
        self.context = context[-3000:]
        self.api = api or OpenAI()
        self.document = Document()
        self.reading = Reading("")
        self.task = None
        self.finalizer = None
        self.changed = asyncio.Event()
        self.first = self.latest = None
        self.ending = self.closed = False
        self.failed = None
        self.skipped = None
        self.retry_at = 0
        self.interrupted = None
        self.checked = None

    def show(self, reading):
        self.reading = reading
        try:
            self.observe(self.document.frame, reading)
        except Exception:
            self.visible = False

    def update(self, text, *, stable=False):
        """Replace the cumulative transcript. Never wait on the preview or API."""
        if self.closed or self.ending or text == self.document.frame.raw:
            return
        previous = self.document.frame
        frame = self.document.update(text)
        if frame.previous is not previous.previous or not text.startswith(previous.raw):
            self.reading = Reading("")
        if len(text) > MAX_TEXT:
            self.failed = "Luna limit reached"
        self.show(self.reading)
        if not self.failed:
            self.schedule(stable)

    def schedule(self, stable):
        now = asyncio.get_running_loop().time()
        self.first = self.first or now
        self.latest = now - .35 if stable else now
        self.changed.set()
        if self.task is None or self.task.done():
            self.task = asyncio.create_task(self.work())

    async def debounce(self):
        # Avoid starvation in a stream which never pauses between partials.
        while not self.ending:
            delay = min(self.first + 1.4, self.latest + .35) - asyncio.get_running_loop().time()
            if delay <= 0:
                break
            self.changed.clear()
            try:
                async with asyncio.timeout(delay):
                    await self.changed.wait()
            except TimeoutError:
                break
        self.first = None

    async def work(self):
        doc = self.document
        try:
            while self.checked is not doc.frame and not self.failed:
                await self.debounce()
                frame = doc.frame
                self.checked = frame
                if len(doc.revisions) >= MAX_EDITS and frame.fresh.strip():
                    self.skipped = "Luna edit limit reached"
                    self.show(Reading(self.skipped))
                    return

                def report(reading):
                    if frame is doc.frame:
                        self.show(reading)

                live = not self.ending
                if live and asyncio.get_running_loop().time() < self.retry_at:
                    self.interrupted = frame
                    continue
                try:
                    shown = self.displayed(frame) if self.displayed and self.visible else None
                    rev = await consider(self.api, frame, self.context, self.repairs, report,
                                         visible=self.visible, published=shown)
                except (Unavailable, ExceptionGroup):
                    if live:
                        self.interrupted = frame
                    self.skipped = "Luna unavailable for part of this recording"
                    self.retry_at = asyncio.get_running_loop().time() + 1
                    self.show(Reading(self.skipped))
                    continue
                if rev is None:
                    continue
                try:
                    updated = doc.commit(frame, rev, allow_append=True)
                except Refused:
                    continue  # ASR rewrote this request while the writer worked.
                self.show(self.reading if updated.mark else Reading(""))
                if not updated.fresh.strip():
                    self.checked = updated
                else:
                    self.schedule(True)  # More speech after the request, possibly another one.
        except Exception:
            self.failed = "Luna unavailable"
            self.show(Reading(self.failed))

    async def recheck(self):
        # A later "end quote" can change the meaning of an apparently complete
        # instruction. Verify earlier evidence against the authoritative final.
        doc = self.document
        slots = asyncio.Semaphore(4)

        async def check(revision, later):
            async with slots:
                return await still_valid(self.api, doc.frame.raw, revision, later)

        checks = {}
        async with asyncio.TaskGroup() as group:
            for index, rev in enumerate(doc.revisions):
                if rev.evidence != doc.frame.raw:
                    checks[index] = group.create_task(check(rev, doc.revisions[index+1:]))
        for index, task in checks.items():
            if not task.result():
                del doc.revisions[index:]
                doc.update(doc.frame.raw)
                self.skipped = "Luna could not confirm a change. Kept the rest as spoken"
                self.show(Reading("Kept as spoken"))
                break

    async def finish(self, text, *, timeout=6):
        if self.closed or self.ending:
            raise RuntimeError("Recording already closed")
        self.update(text, stable=True)
        self.ending = True
        self.changed.set()
        self.finalizer = asyncio.create_task(self._finish(text, timeout))
        try:
            return await self.finalizer
        finally:
            await self.close()

    async def _finish(self, text, timeout):
        try:
            async with asyncio.timeout(timeout):
                if self.task:
                    await self.task
                # A final identical transcript normally needs no more work.
                # Retry only a live check lost to an outage or its backoff.
                # A refusal is final. Never replay an older snapshot.
                if not self.failed and self.interrupted is self.document.frame:
                    self.checked = self.interrupted = self.skipped = None
                    self.task = asyncio.create_task(self.work())
                    await self.task
                if not self.failed:
                    await self.recheck()
        except TimeoutError:
            self.failed = "Luna timed out"
        except Exception:
            self.failed = "Luna unavailable"
        if self.failed:
            self.document = Document()
            self.document.update(text)
            self.show(Reading(self.failed))
            return Result(text, self.failed + ". Kept the original transcript")
        return Result(self.document.frame.text, self.skipped)

    async def close(self):
        if self.closed:
            return
        self.closed = True
        pending = [task for task in (self.finalizer, self.task) if task and not task.done()]
        for task in pending:
            task.cancel()
        await asyncio.gather(*pending, return_exceptions=True)
        with contextlib.suppress(Exception):
            await self.api.close()
