"""Per-pipeline speech editing. Opening this page never contacts a provider."""
import asyncio
import time

from PySide6.QtGui import QColor, QTextCharFormat
from PySide6.QtWidgets import QButtonGroup, QCheckBox, QPlainTextEdit, QTextEdit

from .gallery import plain
from .theme import Button, GOLD, MINT, RED, SKY, caption, font, label, line, note, panel, rule
from .ui import Page
from ...core.engines import RECOGNITION, STREAMING
from ...shape.luna.session import Session

SAMPLE = "I opened the red folder on the desktop."
REQUEST = "Luna, change red to blue. Thank you."


def disclosure(mode, repairs, context):
    scope = ("Luna checks ordinary speech for spelling, too." if repairs else
             "Luna looks for requests and replies to edits.")
    memory = ("It may include the last result from this window for 60 seconds. Tabs share a window."
              if context else "It uses only this recording.")
    effect = ("Edits go to the next filter or delivery." if mode == "apply" else
              "Preview passes the original words, including requests, to later steps.")
    return f"Transcript text goes to OpenAI using your API key. Usage may be billed. {scope} {memory} {effect}"


class Settings(Page):
    title = "Filter Studio   /   Luna"
    width_hint = 746
    height_hint = 757
    hint = "Changes stay in the timeline until you save the pipeline."

    def __init__(self, shell, stage, accept, *, adding):
        super().__init__(shell)
        self.accept = accept
        self.body.addLayout(line(label("Edit as you speak", 22, weight=500), None,
                                 label("GPT-6 Luna   ·   OpenAI", 14, SKY, 500)))
        sample = panel(self.body, gap=8)
        sample.addLayout(line(caption("Example"), None, Button("Try with text", self.try_text)))
        sample.addWidget(note("“I opened the red folder. Luna, change red to blue.”"))
        marked = label("blue", 20, GOLD, 500)
        mark_font = marked.font()
        mark_font.setUnderline(True)
        marked.setFont(mark_font)
        sample.addLayout(line(label("I opened the", 20), marked, label("folder.", 20), None, gap=5))
        sample.addWidget(note("Yellow marks an edit. Red strikes out a removal. Say “Luna, undo that” to reverse it."))
        mode = panel(self.body)
        mode.addWidget(caption("What goes to the next step"))
        self.group = QButtonGroup(self)
        self.preview = Button("Preview only")
        self.apply = Button("Apply edits")
        for i, button in enumerate((self.preview, self.apply)):
            button.setCheckable(True)
            self.group.addButton(button, i)
        self.initial = self.apply if stage["mode"] == "apply" else self.preview
        self.initial.setChecked(True)
        mode.addLayout(line((self.preview, 1), (self.apply, 1)))
        self.effect = note()
        mode.addWidget(self.effect)
        mode.addWidget(rule())
        self.repairs = QCheckBox("Also check spelling as I dictate")
        self.repairs.setChecked(stage["repairs"])
        mode.addWidget(self.repairs)
        mode.addWidget(note("Luna can correct names and terms even when you don’t address it."))
        self.context = QCheckBox("Remember the last result for 60 seconds")
        self.context.setChecked(stage["context"])
        mode.addWidget(self.context)
        mode.addWidget(note("Up to 3,000 characters in the same pipeline and window. Tabs can share a window."))
        current = panel(self.body, gap=8)
        self.timing = label("", 15, MINT, 500, wrap=True)
        current.addLayout(line((self.timing, 1), Button("Overlay settings", self.overlay, "link")))
        self.guidance = note()
        current.addWidget(self.guidance)
        self.commit = Button("Add to timeline" if adding else "Update step", self.save, "primary")
        self.body.addLayout(line((note("Sends transcript text to OpenAI using your API key. Usage may be billed."), 1),
                                 self.commit))
        self.group.idToggled.connect(self.refresh)
        self.session.changed.connect(self.refresh)
        self.refresh()

    def shown(self):
        self.refresh()
        super().shown()

    def refresh(self, *_):
        preview = self.preview.isChecked()
        self.effect.setText("Keep the original words, including instructions. Show the proposed changes on screen."
                            if preview else "Use the edited words. History keeps the original. Later filters still run.")
        engine = self.session.data.get("engine")
        route = RECOGNITION.get(engine)
        words = (self.home.root / "show-words").exists()
        if engine in ("parakeet", "parakeet-classic") or self.shell.protocols.get(engine) == "process":
            timing = "Unavailable for the phrase listener"
            detail = "Choose an on-demand recording mode to use Luna."
        elif preview and not words:
            timing = "Preview is off · Enable word display"
            detail = "Without an overlay, Preview skips the model. Change this in Overlay settings."
        elif not engine:
            timing, detail = "Recorder offline", "You can still try a text example or save this step."
        elif route and route.words_during_capture:
            timing = f"{route.label}   ·   While speaking and at stop"
            detail = ("Say “Luna” for feedback. Streaming revisions do not identify when you spoke each word."
                      if route.mode == STREAMING else
                      "You can respond to a visible edit in a later segment, or address Luna by name.")
            if not words:
                detail = "Edits still run with the overlay off. Address Luna by name to give feedback."
        else:
            timing = (route.label if route else "This engine") + "   ·   After stop"
            detail = "Choose Segmented or a Streaming model with interim words for edits during speech."
        self.timing.setText(timing)
        self.guidance.setText(detail)

    def overlay(self):
        from .extras import Overlay
        self.shell.open(Overlay)

    def try_text(self):
        self.shell.open(Example, self.repairs.isChecked())

    def save(self):
        step = dict(type="luna", mode="apply" if self.apply.isChecked() else "preview",
                    repairs=self.repairs.isChecked(), context=self.context.isChecked())
        self.shell.back()
        self.accept(step)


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
        self.output.clear()
        self.removed.hide()
        self.signal.clear()
        text = self.text()
        active = "Commands and spelling" if self.repairs else "Commands only"
        self.status.setText("Keep the two fields within 6,000 characters." if len(text) > 6000 else
                            "Text changed. Run another test when the current request finishes." if self.busy else
                            f"{active}   ·   No earlier context")
        self.send.setEnabled(not self.busy and 0 < len(text) <= 6000)

    def submit(self):
        if not self.send.isEnabled() or self.busy:
            return
        text, serial, repairs = self.text(), self.serial, self.repairs
        self.busy = True
        self.send.setEnabled(False)
        self.output.clear()
        self.signal.clear()
        self.removed.hide()
        self.status.setText("Checking the instruction…")

        def done(reply):
            if self.serial == serial:
                self.render(*reply)

        def failed(_):
            if self.serial == serial:
                self.status.setText("Couldn’t run Luna. Check the OpenAI key and connection.")

        def finish():
            self.busy = False
            if serial != self.serial:
                self.changed()
            else:
                self.send.setEnabled(True)
        self.run(lambda: asyncio.run(sample(text, repairs)), done, failed=failed, finally_=finish)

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
        self.status.setText(result.warning or ("Left as spoken" if result.text == self.text() else
                                               "Proposed change   ·   Only the text above was tested."))
