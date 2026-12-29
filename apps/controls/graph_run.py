"""An explicitly requested test. Values and timings belong to this open draft only."""
from __future__ import annotations

import json
from time import monotonic

from PySide6.QtCore import Qt, QTimer, Signal
from PySide6.QtWidgets import QFrame, QMenu, QPlainTextEdit, QSizePolicy, QSplitter, QWidget

from ...post import worker
from ...post.studio import DEMOS
from .results import stamp
from .session import Trial
from .theme import Button, Choice, GOLD, MINT, MUTED, RED, SKY, box, caption, font, label, line

SAMPLE = DEMOS["reading-card"][1]


async def evaluate(root, path, text, draft, linked):
    return await worker.launch(root, path, text, draft=draft, linked=linked, trace=True)


class Bench(QFrame):
    results = Signal(object)
    execute = Signal()

    def __init__(self, page):
        super().__init__()
        self.page = page
        self.setObjectName("bench")
        self.setStyleSheet("""
            QFrame#bench {background:#19212d; border:1px solid #303e51; border-radius:10px;}
            QFrame#bench QPlainTextEdit {background:#111822; padding:6px;}
            QFrame#bench QPushButton {padding:4px 8px;}
            QFrame#bench QComboBox {padding:4px 9px;}
        """)
        self.task = self.reply = None
        self.version = 0
        self.timer = QTimer(self, interval=200)
        self.timer.timeout.connect(self.elapsed)
        self.history = Button("History ▾", self.choose, "link", name="Load a take from history")
        self.from_history = False
        self.input = QPlainTextEdit()
        self.input.setAccessibleName("Test input")
        self.input.setPlaceholderText("Type a phrase here or choose a take from History…")
        self.input.setFont(font(15))
        self.input.setMinimumSize(105, 58)
        self.input.textChanged.connect(self.reset)
        self.output = QPlainTextEdit()
        self.output.setAccessibleName("Test output")
        self.output.setReadOnly(True)
        self.output.setFont(font(15))
        self.output.setMinimumSize(105, 58)
        self.output.setPlaceholderText("Run the file to see what it returns.")
        self.picker = Choice("Inspect test values")
        self.picker.currentIndexChanged.connect(self.display)
        self.details = Button("{ }", self.display, name="Show fields and input names")
        self.details.setToolTip("Inspect fields, named outputs and input bindings")
        self.details.setCheckable(True)
        self.copy = Button("Copy", self.copy_result, name="Copy test output")
        self.go = Button("▶  Run test", self.execute.emit, "primary", name="Run test")
        self.go.setMinimumSize(106, 38)
        self.go.setToolTip("Test this draft   Ctrl+Enter")
        self.cancel = Button("Stop", self.stop, "danger", name="Stop test")
        self.cancel.hide()
        self.status = label("", 13, MUTED)
        self.status.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.status.setMinimumWidth(30)
        self.split = QSplitter(Qt.Horizontal)
        self.split.setHandleWidth(10)
        self.split.setChildrenCollapsible(False)
        for header, edit in ((line(caption("Input"), self.history, None, self.cancel, self.go, gap=4), self.input),
                             (line((self.picker, 1), self.details, self.copy, gap=4), self.output)):
            pane = QWidget()
            layout = box(pane, vertical=True, gap=5)
            layout.addLayout(header)
            layout.addWidget(edit, 1)
            self.split.addWidget(pane)
        self.split.setSizes([295, 360])
        content = box(self, vertical=True, gap=6, margin=(10, 7, 10, 8))
        content.addWidget(self.split, 1)
        content.addWidget(self.status)
        self.reset()

    def say(self, text, color=MUTED):
        self.status.setStyleSheet(f"color:{color}")
        self.status.setText(text)
        self.status.setToolTip(text)

    def reset(self):
        self.version += 1
        self.reply = None
        self.port = ""
        self.output.clear()
        self.output.setPlaceholderText("Run the file to see what it returns.")
        self.details.setChecked(False)
        self.details.setEnabled(False)
        self.copy.setEnabled(False)
        self.picker.fill([("Result", None)])
        self.picker.setEnabled(False)
        if self.task:
            self.stop()
        else:
            self.say("Tests skip GRUVE paste. Trusted Python can still contact providers or act on this computer.")
        self.results.emit([])

    def choose(self):
        def show(rows):
            menu = QMenu(self)
            menu.addAction("Use example phrase").triggered.connect(lambda: self.load(SAMPLE))
            menu.addAction("Clear input").triggered.connect(lambda: self.load(""))
            if rows:
                menu.addSeparator()
            for row in rows:
                heading = f"{stamp(row['started'])}   ·   {row.get('preset') or 'Unprocessed'}   ·   {row['status']}"
                child = menu.addMenu(heading)
                for name, key in (("Original words", "raw"), ("Saved result", "text")):
                    child.addAction(name).triggered.connect(
                        lambda _, item=row, field=key: self.load(item[field], history=True))
            menu.setAttribute(Qt.WA_DeleteOnClose)
            menu.popup(self.history.mapToGlobal(self.history.rect().bottomLeft()))
        self.page.run(self.page.session.history.recent, show)

    def load(self, text, *, history=False):
        self.from_history = history
        self.input.setPlainText(text)
        if history:
            self.say("Copied from History. Run sends this text through the open file.", GOLD)

    def elapsed(self):
        self.say(f"Running {self.name}  ·  {monotonic()-self.began:.1f} s", SKY)

    def run(self, root, path, draft, linked=None):
        if self.task:
            return
        self.reset()
        version = self.version
        text = self.input.toPlainText()
        self.name = path.name
        self.go.hide()
        self.cancel.show()
        self.cancel.setEnabled(True)
        self.history.setEnabled(False)
        self.input.setReadOnly(True)
        self.task = task = Trial()
        self.began = monotonic()
        self.elapsed()
        self.timer.start()

        def done(reply):
            if task.cancelled.is_set() or reply is None or self.version != version:
                self.say("Test stopped. No result stored.", GOLD)
                return
            self.reply = reply
            events = reply["events"]
            names = list(dict.fromkeys(event["name"] for event in events))
            self.picker.fill([("Result", None), *((name, name) for name in names)])
            self.picker.setEnabled(bool(names))
            self.details.setEnabled(True)
            self.results.emit(events)
            self.display()
            count = len(reply["values"])
            effect = ("Paste held for test" if reply["delivery"] is not None else
                      "No values returned" if not count else "No paste requested")
            self.say(f"{path.name}  ·  {effect}  ·  {count} result{'s' if count != 1 else ''}  ·  "
                     f"{monotonic()-self.began:.2f} s", MINT)

        def finish():
            self.task = None
            self.timer.stop()
            self.go.show()
            self.cancel.hide()
            self.history.setEnabled(True)
            self.input.setReadOnly(False)

        self.page.run(lambda: task.run(evaluate, root, path, text, draft, linked), done,
                      failed=lambda error: self.say(error, RED), finally_=finish, finish_on_close=True)

    def stop(self):
        if self.task:
            self.task.cancel()
            self.cancel.setEnabled(False)
            self.say("Stopping…", GOLD)

    def inspect(self, name, port=""):
        if self.reply:
            self.picker.blockSignals(True)
            self.picker.setCurrentIndex(max(0, self.picker.findData(name)))
            self.picker.blockSignals(False)
            self.port = port
            self.display()

    def display(self, *_):
        if self.reply is None:
            return
        if self.sender() is self.picker:
            self.port = ""
        name = self.picker.currentData()
        values = self.reply["values"] if name is None else [
            event for event in self.reply["events"] if event["name"] == name and event["state"] == "value"]
        if self.port and name is not None:
            values = [event for event in values if self.port in event["ports"]]
        if self.details.isChecked():
            text = json.dumps(values, ensure_ascii=False, indent=2)
        elif name is None:
            text = worker.output(self.reply)
        else:
            texts = [v["text"] for v in values if v["text"] is not None]
            text = "\n".join(texts) if texts else None
        self.output.setPlainText(text or "")
        self.output.setPlaceholderText("No values" if not values else
                                       "Empty text" if text == "" else "No text. Open { } to see fields.")
        self.copy.setEnabled(bool(text))

    def copy_result(self):
        from ...deliver.desktop import copy_clipboard
        text = self.output.toPlainText()
        self.page.run(lambda: copy_clipboard(text), lambda _: self.page.shell.notify("Copied test output"))
