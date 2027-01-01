"""The box under the graph's description: say what you want, pick a model, and press Generate."""
import json

from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QTextCursor
from PySide6.QtWidgets import QWidget

from ...core import files
from .generator import MODELS, Choice as Picked
from .theme import Button, Choice, MUTED, RED, box, font, label, line
from .visual_properties import Long

# Four boxes and a button share one narrow row.
SHORTER = {"minimal": "min", "medium": "med"}
SMALL = "QComboBox { padding:3px 14px 3px 6px; } QComboBox::drop-down { width:0; }"


class Prompt(Long):
    """A text field where Ctrl+Enter sends."""

    def __init__(self, send):
        super().__init__(180)
        self.send = send

    def event(self, event):
        # Studio has Ctrl+Enter for "try it". In this field it sends the request.
        if event.type() in (QEvent.ShortcutOverride, QEvent.KeyPress) and event.key() in (Qt.Key_Return, Qt.Key_Enter) \
                and event.modifiers() & Qt.ControlModifier:
            if event.type() == QEvent.KeyPress:
                self.send()
            event.accept()
            return True
        return super().event(event)


class PromptBox(QWidget):
    def __init__(self, memory, send, stop):
        super().__init__()
        self.memory, self.send, self.stop, self.running = memory, send, stop, False
        column = box(self, vertical=True, gap=7)
        self.text = Prompt(lambda: self.pressed())
        self.text.setPlaceholderText("Say what the graph should do, or what to change next")
        self.text.setAccessibleName("What to generate")
        column.addWidget(self.text)
        self.model, self.effort = Choice("Model"), Choice("Reasoning")
        self.speed, self.context = Choice("Speed"), Choice("Context size")
        self.go = Button("Generate", self.pressed, "primary")
        self.go.setToolTip("Ctrl+Enter")
        self.go.setFont(font(12, 600))
        self.go.setFixedHeight(28)
        self.go.setStyleSheet("padding:0 9px")
        for combo in (self.model, self.effort, self.speed, self.context):
            combo.setFont(font(12))
            combo.setFixedHeight(28)
            combo.setStyleSheet(SMALL)
        column.addLayout(line((self.model, 9), (self.effort, 6), (self.speed, 6), (self.context, 4), self.go, gap=4))
        self.status = label("", 12, MUTED, wrap=True)
        self.status.hide()
        column.addWidget(self.status)
        try:
            last = json.loads(memory.read_text(encoding="utf-8"))
            assert isinstance(last, dict)
        except (OSError, ValueError, AssertionError):
            last = {}
        self.model.fill([(m.title, m.selector) for m in MODELS], last.get("model", "openai-codex/gpt-6.2-sol"))
        self.offer(last)
        self.model.currentIndexChanged.connect(lambda _: self.offer(self.wanted()))

    def chosen_model(self):
        return next(m for m in MODELS if m.selector == self.model.currentData())

    def offer(self, last):
        """Only the boxes that mean something for this model are there."""
        model = self.chosen_model()
        self.model.setToolTip(model.selector)
        effort = last.get("effort", "medium")
        self.effort.fill([(SHORTER.get(level, level), level) for level in model.efforts], effort if effort in model.efforts else
                         next((level for level in ("medium", "low", "high") if level in model.efforts), model.efforts[0]))
        self.speed.fill([("Normal", ""), *model.speeds], last.get("speed", ""))
        self.speed.setVisible(bool(model.speeds))
        self.context.fill([("Std", False), ("900k", True)] if model.long else [], bool(last.get("long")))
        self.context.setVisible(model.long)

    def wanted(self):
        return {"model": self.model.currentData(), "effort": self.effort.currentData(),
                "speed": self.speed.currentData() or "", "long": bool(self.context.currentData())}

    def choice(self):
        wanted = self.wanted()
        return Picked(self.chosen_model(), wanted["effort"], wanted["speed"], wanted["long"])

    def pressed(self):
        if self.running:
            self.stop()
            return
        request = self.text.toPlainText().strip()
        if not request:
            self.say("Write what you want first.")
            self.text.setFocus()
            return
        try:
            files.save(self.memory, json.dumps(self.wanted()))
        except OSError:
            pass
        self.send(request, self.choice())

    def busy(self, running):
        self.running = running
        self.go.setText("Stop" if running else "Generate")
        self.go.setAccessibleName(self.go.text())

    def say(self, text, failed=False):
        self.status.setText(text[:600])
        self.status.setStyleSheet(f"background:transparent; color:{RED if failed else MUTED}")
        self.status.setVisible(bool(text))

    def sent(self):
        """The request was carried out. The next one starts on an empty field."""
        self.text.clear()
        self.text.moveCursor(QTextCursor.End)
