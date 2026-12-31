"""Per-pipeline speech editing. Opening this page never contacts a provider."""
import asyncio
import threading
import time
from contextlib import suppress

from PySide6.QtCore import QSize, Qt
from PySide6.QtGui import QColor, QTextCharFormat
from PySide6.QtWidgets import QBoxLayout, QButtonGroup, QCheckBox, QPlainTextEdit, QTextEdit, QWidget

from .gallery import plain
from .theme import Button, GOLD, MUTED, RED, SKY, box as layout, caption, font, label, line, note, panel
from .timeline_art import VIOLET
from .ui import Page
from ...core.engines import RECOGNITION
from ...shape.luna.judge import ADDRESS
from ...shape.luna.session import Session

SAMPLE = "I opened the red folder on the desktop."
REQUEST = "Luna, change red to blue. Thank you."


def capture_details(engine, protocols):
    """Match engine_spec precedence. A custom launcher may lack interim words."""
    if engine in protocols:
        return None, protocols[engine] == "process"
    if engine == "parakeet-classic" and "parakeet" in protocols:
        return None, protocols["parakeet"] == "process"
    return RECOGNITION.get(engine), engine in ("parakeet", "parakeet-classic")


class Card(Button):
    """One of three choices, with what it sends, shows and passes on."""
    def __init__(self, name, *sentences):
        super().__init__("", None, "card", name=". ".join((name, *sentences)))
        self.setCheckable(True)
        self.setStyleSheet(
            "QPushButton#card {background:#212b3a; border:1px solid #354254; border-radius:9px; padding:0;}"
            "QPushButton#card:hover {background:#263245;}"
            f"QPushButton#card:checked {{background:rgba(209,183,255,24); border:1px solid {VIOLET};}}"
            f"QPushButton#card:focus {{border:2px solid {SKY};}} QPushButton#card:disabled {{background:#1c2430;}}")
        body = layout(self, vertical=True, gap=3, margin=(12, 9, 12, 10))
        self.heading = label(name, 15, weight=500)
        body.addWidget(self.heading)
        self.lines = [label(text, 13, MUTED, wrap=True) for text in sentences]
        for text in self.lines:
            body.addWidget(text)
        body.addStretch()
        for text in (self.heading, *self.lines):
            text.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.toggled.connect(lambda on: self.heading.setText(("●  " if on else "") + name))

    def hasHeightForWidth(self):
        return True

    def heightForWidth(self, width):
        return self.layout().heightForWidth(width)

    def sizeHint(self):
        return self.layout().sizeHint()

    def minimumSizeHint(self):
        return QSize(120, self.layout().heightForWidth(max(120, self.width())))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.setMinimumHeight(self.layout().heightForWidth(self.width()))

    def keyPressEvent(self, event):
        step = {Qt.Key_Left: -1, Qt.Key_Right: 1}.get(event.key())
        if step and self.group():
            cards = self.group().buttons()
            card = cards[(cards.index(self) + step) % len(cards)]
            card.setFocus()
            card.click()
        else:
            super().keyPressEvent(event)


class LunaPanel(QWidget):
    """Off, Preview or Use edits. A choice changes the draft only. It never sends or saves anything."""
    MODES = (None, "preview", "apply")

    def __init__(self, timeline):
        super().__init__()
        self.timeline = timeline
        body = layout(self, vertical=True, gap=9)
        row = layout(gap=9)
        self.group = QButtonGroup(self)
        self.off = Card("Off", "Nothing is sent for Luna.", "Step 1 gets what you said.")
        self.preview = Card("Preview", "OpenAI gets your words. You see Luna’s changes.",
                            "Step 1 still gets what you said.")
        self.apply = Card("Use edits", "OpenAI gets your words. Luna’s changes are kept.",
                          "Step 1 gets the edited words.")
        for i, card in enumerate((self.off, self.preview, self.apply)):
            self.group.addButton(card, i)
            row.addWidget(card, 1)
        body.addLayout(row)
        self.example = label("", 14, wrap=True)
        self.example.setTextFormat(Qt.RichText)
        body.addWidget(self.example)
        self.repairs = QCheckBox("Also fix spelling without being asked")
        self.context = QCheckBox("Remember my last result for 60 seconds")
        self.context.setToolTip("Up to 3,000 characters, in the same pipeline and window. Tabs can share a window.")
        self.trial = Button("Try with text", self.try_text)
        self.options = QBoxLayout(QBoxLayout.LeftToRight)
        self.options.setSpacing(9)
        self.options.addWidget(self.repairs)
        self.options.addWidget(self.context)
        self.options.addStretch()
        self.options.addWidget(self.trial, 0, Qt.AlignLeft)
        body.addLayout(self.options)
        self.guidance = label("", 13, MUTED, wrap=True)
        body.addWidget(self.guidance)
        body.addStretch()
        self.group.idClicked.connect(lambda _: self.choose())
        for option in (self.repairs, self.context):
            option.clicked.connect(lambda _: self.choose())

    def minimumSizeHint(self):
        return QSize(330, super().minimumSizeHint().height())  # The options stack before they are cut.

    def resizeEvent(self, event):
        super().resizeEvent(event)
        need = sum(w.sizeHint().width() for w in (self.repairs, self.context, self.trial)) + 3*self.options.spacing()
        self.options.setDirection(QBoxLayout.LeftToRight if self.width() >= need else QBoxLayout.TopToBottom)

    def show_step(self, step, *, live, listener, terminal, words, approved):
        mode = step["mode"] if step else None
        self.group.button(self.MODES.index(mode)).setChecked(True)
        if step:
            self.repairs.setChecked(step["repairs"])
            self.context.setChecked(step["context"])
        for card in (self.preview, self.apply):
            card.setEnabled(not terminal)
        for option in (self.repairs, self.context):
            option.setEnabled(bool(step))
        said = "I opened the red folder. Luna, change red to blue."
        edited = f"I opened the <span style='color:{GOLD}; font-weight:600'>blue</span> folder."
        quiet = f"<span style='color:{MUTED}'>"
        self.example.setText(
            f"{quiet}You say&nbsp; </span>{said}<br>" +
            (f"{quiet}You see&nbsp; </span>{edited}&nbsp;&nbsp; " if mode == "preview" else "") +
            f"{quiet}Step 1 gets&nbsp; </span>{edited if mode == 'apply' else said}")
        if terminal:
            text = "This pipeline ends in a command. Luna needs pasted text, so it stays off."
        elif listener:
            text = "Your recognizer sends whole phrases, so Luna does not run with it. Choose another mode in Speech to text."
        elif mode == "preview" and not approved:
            text = ("GPT-6 Luna from OpenAI, with your key. Usage is billed. Nothing is sent until you approve this "
                    "when you save or apply. Edits then show in their own window" +
                    ("." if words else ", even though Words on screen is off."))
        else:
            when = "while you speak and when you stop" if live else "when you stop, because this model has no live words"
            text = f"GPT-6 Luna from OpenAI, with your key. Usage is billed. Luna works {when}."
            if mode is None:
                text = f"If you turn it on, Luna works {when}. It uses GPT-6 Luna from OpenAI, with your key."
        self.guidance.setText(text)

    def stage(self):
        mode = self.MODES[self.group.checkedId()]
        return mode and dict(type="luna", mode=mode, repairs=self.repairs.isChecked(), context=self.context.isChecked())

    def choose(self):
        self.timeline.set_luna(self.stage())

    def try_text(self):
        self.timeline.shell.open(Example, self.repairs.isChecked() and self.group.checkedId() > 0)


class Trial:
    """Cancel remaining provider requests even when the user leaves mid-test."""
    def __init__(self):
        self.cancelled = threading.Event()
        self.worker = None

    def cancel(self):
        if self.cancelled.is_set():
            return
        self.cancelled.set()
        if worker := self.worker:
            with suppress(RuntimeError):  # The event loop may already be closed.
                worker.get_loop().call_soon_threadsafe(worker.cancel)

    def run(self, text, repairs):
        async def work():
            self.worker = asyncio.current_task()
            try:
                if not self.cancelled.is_set():
                    return await sample(text, repairs)
            finally:
                self.worker = None
        try:
            return asyncio.run(work())
        except asyncio.CancelledError:
            return None


async def sample(text, repairs):
    def observe(frame, reading):
        if reading.score is not None:
            readings.append(reading)
    readings = []
    started = time.monotonic()
    session = Session(observe, repairs=repairs, visible=False)
    try:
        result = await session.finish(text)
        return result, session.document.frame.mark, readings[-1] if readings else None, time.monotonic() - started
    finally:
        await session.close()


def score(value):
    if 0 < value < .01:
        return "<1%"
    if .99 < value < 1:
        return ">99%"
    return f"{value:.0%}"


class Example(Page):
    title = "Luna   /   Try with text"
    width_hint = 745
    height_hint = 820
    hint = "This test doesn’t record, paste, use earlier dictations or save to History."

    def __init__(self, shell, repairs):
        super().__init__(shell)
        self.repairs = repairs
        self.body.addLayout(line(label("Try an edit", 22, weight=500), None, Button("Reset example", self.reset)))
        group = panel(self.body, gap=9)
        self.initial = self.phrase = self.field(group, "Starting text", SAMPLE)
        self.request = self.field(group, "Spoken instruction or continuation", REQUEST)
        self.send = Button("Test with OpenAI", self.submit, "primary")
        group.addLayout(line((note("This test sends the text above to OpenAI using your API key. Usage may be billed."), 1),
                             self.send))
        result = panel(self.body)
        self.signal = label("", 14, SKY, 500, wrap=True)
        result.addLayout(line(caption("Proposed text"), (self.signal, 1)))
        self.output = QTextEdit()
        self.output.setReadOnly(True)
        self.output.setAccessibleName("Proposed text")
        self.output.setFont(font(17))
        self.output.setFixedHeight(132)
        self.output.setPlaceholderText("Change either field, then run the test.")
        result.addWidget(self.output)
        self.removed = note("", RED)
        result.addWidget(self.removed)
        self.status = note()
        result.addWidget(self.status)
        self.body.addWidget(note("Request estimates whether you’re addressing Luna. Complete estimates whether the "
                                 "instruction has ended. Word flags a possible spelling issue. These scores don’t "
                                 "measure the quality of an edit."))
        self.serial = 0
        self.busy = False
        self.trial = None
        self.changed()

    def field(self, group, name, value):
        group.addWidget(caption(name))
        field = QPlainTextEdit()
        field.setTabChangesFocus(True)
        field.setAccessibleName(name)
        field.setPlainText(value)
        field.setFixedHeight(82)
        field.textChanged.connect(self.changed)
        group.addWidget(field)
        return field

    def reset(self):
        self.phrase.setPlainText(SAMPLE)
        self.request.setPlainText(REQUEST)
        self.changed()
        self.phrase.setFocus()

    def text(self):
        return " ".join(s for s in (plain(self.phrase).strip(), plain(self.request).strip()) if s)

    def changed(self):
        self.serial += 1
        if self.trial:
            self.trial.cancel()
        self.output.clear()
        self.removed.hide()
        self.signal.clear()
        text = self.text()
        active = "Commands and spelling" if self.repairs else "Commands only"
        self.status.setText("Keep the two fields within 6,000 characters." if len(text) > 6000 else
                            "Stopping the previous example…" if self.busy else
                            f"{active}   ·   No earlier context")
        self.send.setEnabled(not self.busy and 0 < len(text) <= 6000)

    def dispose(self):
        super().dispose()
        if self.trial:
            self.trial.cancel()

    def submit(self):
        if not self.send.isEnabled() or self.busy:
            return
        text, serial, repairs = self.text(), self.serial, self.repairs
        self.output.clear()
        self.signal.clear()
        self.removed.hide()
        if not repairs and not ADDRESS.search(text):
            self.signal.setText("Local check")
            self.output.setPlainText(text)
            self.status.setText("No Luna or Decisions address. Nothing was sent to OpenAI.")
            return
        self.busy = True
        self.send.setEnabled(False)
        self.trial = trial = Trial()
        self.status.setText("Checking the instruction…")

        def done(reply):
            if self.serial == serial and reply is not None:
                self.render(*reply)

        def failed(_):
            if self.serial == serial:
                self.status.setText("Couldn’t run Luna. Check the OpenAI key and connection.")

        def finish():
            self.busy = False
            self.trial = None
            if serial != self.serial:
                self.changed()
            else:
                self.send.setEnabled(True)
        self.run(lambda: trial.run(text, repairs), done, failed=failed, finally_=finish)

    def render(self, result, mark, reading, elapsed):
        signal = []
        if reading:
            kind = "Request" if reading.complete is not None else "Word"
            signal.append(f"{kind} {score(reading.score)}")
            if reading.complete is not None:
                signal.append(f"Complete {score(reading.complete)}")
        signal.append(f"{elapsed:.2f} s")
        self.signal.setText("    ·    ".join(signal))
        cursor = self.output.textCursor()
        normal = QTextCharFormat()
        if mark:
            cursor.insertText(result.text[:mark.start], normal)
            changed = QTextCharFormat()
            changed.setForeground(QColor(GOLD))
            changed.setFontUnderline(True)
            cursor.insertText(mark.after, changed)
            cursor.insertText(result.text[mark.start+len(mark.after):], normal)
            if not mark.after:
                self.removed.setText("Removed   " + mark.before.strip()[:160])
                self.removed.show()
        else:
            cursor.insertText(result.text, normal)
        if result.warning and "unavailable" in result.warning.lower():
            status = "Couldn’t complete the test. Check the OpenAI key, connection and httpx installation."
        elif result.warning:
            status = result.warning
        else:
            status = "Left as written" if result.text == self.text() else "Proposed change   ·   Only this example was tested."
        self.status.setText(status)
