"""Speculative text is private to a recording. Only its final transcript can be delivered."""
import asyncio
from dataclasses import dataclass

from .edit_panel import Panel
from .pipeline import Pipeline
from ..shape.luna.draft import MAX_TEXT
from ..shape.luna.session import Result, Session


@dataclass
class Recent:
    plan: Pipeline
    target: str
    text: str
    expires: float


class Editors:
    """One foreground view and at most one previous delivered excerpt per service."""

    def __init__(self):
        self.foreground = None
        self.previous = self.expiry = None
        self.retiring = set()

    def forget(self):
        if self.expiry:
            self.expiry.cancel()
        self.previous = self.expiry = None

    def remember(self, editor, text):
        if self.foreground is not editor or not editor.target or not editor.plan.luna.context:
            return
        self.forget()
        loop = asyncio.get_running_loop()
        self.previous = Recent(editor.plan, editor.target, text[-3000:], loop.time() + 60)
        self.expiry = loop.call_later(60, self.forget)

    def begin(self, ident, plan, target, show, *, streaming=False):
        if self.foreground:
            panel = self.foreground.panel
            if panel:
                panel.dismiss()
                if panel.worker and not panel.worker.done():
                    self.retiring.add(panel.worker)
                    panel.worker.add_done_callback(self.retiring.discard)
        self.foreground = None
        prior = self.previous
        self.forget()
        if not plan or not plan.luna:
            return None
        context = ""
        if (plan.luna.context and target and prior and prior.target == target and prior.plan == plan
                and asyncio.get_running_loop().time() < prior.expires):
            context = prior.text
        self.foreground = Editor(ident, plan, target, context, show, streaming)
        return self.foreground

    async def close(self):
        self.begin(None, None, None, False)
        await asyncio.gather(*tuple(self.retiring), return_exceptions=True)


class Editor:
    def __init__(self, ident, plan, target, context, show, streaming):
        self.ident, self.plan, self.target = ident, plan, target
        self.streaming = streaming
        self.parts = {}
        self.length = self.pending = 0
        self.done = self.invalid = False
        self.preview = plan.luna.mode == "preview"
        self.panel = Panel(self.preview) if show else None
        self.session = self.new_session(context)
        self.remembered = None

    def new_session(self, context):
        return Session(self.show, repairs=self.plan.luna.repairs, context=context,
                       visible=bool(self.panel), displayed=self.panel.displayed if self.panel else None)

    def show(self, frame, reading):
        if self.panel:
            self.panel.show(frame, reading, self.pending)

    def retarget(self, target):
        if self.done or target == self.target or not self.session.context:
            return
        # Revoke before the stop command yields to a late provider reply.
        # No new view after a possible screen cover. Recheck without the
        # previous excerpt when the authoritative transcript arrives.
        self.invalid = True
        self.session.context = ""
        if self.session.task:
            self.session.task.cancel()
        if self.panel:
            self.panel.dismiss()

    def hidden_preview(self):
        return self.preview and (not self.panel or self.panel.failed or self.panel.stopped)

    def update(self, packet):
        if self.done or self.invalid or packet.get("id") != self.ident or self.hidden_preview():
            return
        part = packet.get("segment")
        if not isinstance(part, dict) or part.get("type") != "segment":
            return
        number, state, text = part.get("id"), part.get("state"), part.get("text")
        if (type(number) is not int or not 1 <= number <= 4096 or not isinstance(text, str)
                or state not in ("listening", "pending", "text", "corrected")):
            self.invalid = True
            return
        previous = self.parts.get(number)
        stable = state in ("text", "corrected")
        value = text.strip() if stable or self.streaming and state == "pending" else None
        self.length += len(value or "") - len(previous or "")
        if self.length + len(self.parts) > MAX_TEXT:
            self.invalid = True
            return
        self.parts[number] = value
        # A slow first upload may contain the opening quote of a later
        # command. Only expose a contiguous prefix to the judge.
        pieces = []
        self.pending = 0
        for i in range(1, len(self.parts) + 1):
            if self.parts.get(i) is None:
                self.pending = 8
                break
            if self.parts[i]:
                pieces.append(self.parts[i])
        draft = " ".join(pieces)
        if draft == self.session.document.frame.raw:
            self.show(self.session.document.frame, self.session.reading)
        else:
            self.session.update(draft, stable=stable)

    async def finish(self, text, target):
        self.done = True
        self.parts.clear()
        self.pending = 0
        if self.hidden_preview():
            await self.session.close()
            return Result(text, "Luna preview unavailable. Kept the original transcript")
        # Moving to another editor while speaking is allowed. Never carry
        # the previous window's suggestions into the newly selected one.
        if self.invalid or (self.session.context and target != self.target):
            await self.session.close()
            self.session = self.new_session("")
        result = await self.session.finish(text)
        if self.panel:
            self.panel.show(self.session.document.frame, self.session.reading, final=True)
        if self.panel and self.panel.failed:
            message = "Luna view unavailable"
            result = Result(result.text, ". ".join(filter(None, (result.warning, message))))
        if not result.warning and self.plan.luna.context and target and target == self.target:
            self.remembered = text if self.preview else result.text
        return result

    async def close(self):
        if self.panel and not self.panel.ending:
            self.panel.dismiss()
        self.done = True
        self.parts.clear()
        self.remembered = None
        if self.session:
            await self.session.close()
            self.session = None
