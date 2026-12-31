"""The Test strip under the editor. Values and timings belong to this open draft only."""
from __future__ import annotations

import json
from time import monotonic

from PySide6.QtCore import Qt, QTimer, Signal
from PySide6.QtWidgets import QFrame, QLineEdit, QPlainTextEdit, QSizePolicy, QWidget

from ...post import worker
from ...post.studio import DEMOS
from .results import stamp
from .session import Trial
from .graph_menus import Item
from .theme import GLYPHS, Button, Choice, Elided, GOLD, MINT, MUTED, RED, SKY, box, caption, font, label, line

CONTROL = 30  # Every control in the bar has this height.

SAMPLE = DEMOS["reading-card"][1]


async def evaluate(root, path, text, draft, linked):
    return await worker.launch(root, path, text, draft=draft, linked=linked, trace=True)


class Bench(QFrame):
    """The test bar is always in reach. Its result opens as a drawer above it, after a run."""
    results = Signal(object)
    execute = Signal()

    def __init__(self, page):
        super().__init__()
        self.page = page
        self.setObjectName("bench")
        self.setStyleSheet("""
            QFrame#bench {background:#19212d; border:0;}
            QFrame#bar {background:#19212d; border:0; border-top:1px solid #303e51;}
            QFrame#bench QLineEdit {padding:5px 10px;}
            QFrame#bench QPushButton {padding:4px 11px;}
            QFrame#bench QComboBox {padding:4px 9px;}
        """)
        self.task = self.reply = None
        self.version = 0
        self.full = ""  # A take from History can have several lines. The field shows one.
        self.timer = QTimer(self, interval=200)
        self.timer.timeout.connect(self.elapsed)
        self.from_history = False

        self.drawer = QFrame()
        self.drawer.setObjectName("drawer")
        # The drawer carries its own look: in Graph view it sits above the inspector, outside this frame.
        self.drawer.setStyleSheet("""
            QFrame#drawer {background:#19212d; border:0; border-top:1px solid #303e51;}
            QFrame#drawer QPlainTextEdit {background:#111822; padding:5px 7px;}
            QFrame#drawer QPushButton {padding:4px 11px;}
            QFrame#drawer QComboBox {padding:4px 9px;}
        """)
        self.output = QPlainTextEdit()
        self.output.setAccessibleName("Test output")
        self.output.setReadOnly(True)
        self.output.setFont(font(13))
        self.picker = Choice("Inspect test values")
        self.picker.setFont(font(13))
        self.picker.setFixedSize(190, CONTROL)
        self.picker.currentIndexChanged.connect(self.display)
        self.details = Button("Fields", self.display, name="Show fields and input names")
        self.details.setToolTip("Inspect fields, named outputs and input bindings")
        self.details.setCheckable(True)
        self.copy = Button("Copy", self.copy_result, name="Copy test output")
        self.shut = Button(GLYPHS["close"], self.close_drawer, "link", name="Close result")
        self.shut.setToolTip("Close the result   Esc")
        self.status = Elided("", 12, MUTED, mode=Qt.ElideRight)
        for widget in (self.details, self.copy, self.shut):
            widget.setFont(font(13, 500))
            widget.setFixedHeight(CONTROL)
        self.top = top = box(self.drawer, vertical=True, gap=6, margin=(11, 7, 11, 8))
        self.strip = line(caption("Show"), self.picker, (self.status, 1), self.details, self.copy, self.shut, gap=8)
        self.gap = None  # Stands where the status was while the status has a line of its own.
        top.addLayout(self.strip)
        top.addWidget(self.output, 1)
        self.drawer.setFixedHeight(150)
        self.drawer.hide()

        bar = QFrame()
        bar.setObjectName("bar")
        bar.setFixedHeight(48)
        self.scope = Choice("What to test")
        self.scope.setFont(font(13))
        self.scope.setFixedSize(168, CONTROL)
        self.scope.fill([("Whole graph", "graph"), ("Selected node", "node")])
        self.input = QLineEdit()
        self.input.setAccessibleName("Test input")
        self.input.setFont(font(13))
        self.input.setFixedHeight(CONTROL)
        self.input.textEdited.connect(self.typed)
        self.input.textChanged.connect(self.reset)
        self.input.returnPressed.connect(self.execute.emit)
        # A phrase longer than the field is shown from its start again once typing is over.
        self.input.editingFinished.connect(lambda: self.input.setCursorPosition(0))
        self.history = Button(GLYPHS["history"] + "  History", self.choose, name="Load a take from history")
        self.go = Button(GLYPHS["play"] + "  Run test", self.execute.emit, "primary", name="Run test")
        self.go.setToolTip("Test this draft   Ctrl+Enter or F5")
        self.cancel = Button("Stop", self.stop, "danger", name="Stop test")
        self.cancel.hide()
        for widget in (self.history, self.go, self.cancel):
            widget.setFont(font(13, 500))
            widget.setFixedHeight(CONTROL)
        row = box(bar, gap=8, margin=(11, 0, 9, 0))
        self.caption = caption("Test")
        self.only = label("This file", 13, MUTED)  # Without a graph there is nothing to choose between.
        self.only.hide()
        for widget in (self.caption, self.scope, self.only):
            row.addWidget(widget)
        row.addWidget(self.input, 1)
        for widget in (self.history, self.cancel, self.go):
            row.addWidget(widget)
        self.content = content = box(self, vertical=True, gap=0)
        content.addWidget(self.drawer)
        content.addWidget(bar)
        self.setSizePolicy(QSizePolicy.Preferred, QSizePolicy.Fixed)
        self.reset()

    def text(self):
        return self.full or self.input.text()

    def typed(self, *_):
        self.full, self.from_history = "", False

    def whole(self, graph):
        """A graph can be tested whole or one node at a time. A single file is only ever itself."""
        self.scope.setVisible(graph)
        self.only.setVisible(not graph)

    def reveal(self, shown):
        if shown != self.showing():
            self.page.drawer(self.drawer, shown)

    def narrow(self, small):
        """A small window keeps the words and loses labels and a little of the drawer."""
        self.small = small
        self.adapt()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.adapt()

    def adapt(self):
        """Beside a wide chat the bar is short. The phrase keeps its room, the labels give theirs up."""
        small = getattr(self, "small", False)
        tight = self.width() < 560
        self.caption.setVisible(not tight)
        self.scope.setFixedWidth(146 if tight else 168)
        self.scope.setFont(font(12 if tight else 13))
        self.history.setText(GLYPHS["history"] if small or tight else GLYPHS["history"] + "  History")
        self.history.setToolTip("History: load an earlier take")
        self.go.setText(GLYPHS["play"] + ("  Run" if tight else "  Run test"))
        # The promise that a test never pastes is the part of the hint that must not be cut off.
        self.input.setPlaceholderText("Test phrase (never pasted)" if small or tight else
                                      "Test phrase. Never pasted. Model calls are real.")
        # What ran and what dictation would do with it is read in full. Where the row of controls leaves
        # no room for it, it takes a line of its own under them.
        apart = small or tight
        if apart != (self.gap is not None):
            if apart:
                self.strip.removeWidget(self.status)
                self.gap = QWidget()
                self.strip.insertWidget(2, self.gap, 1)
                self.top.insertWidget(1, self.status)
            else:
                self.top.removeWidget(self.status)
                self.strip.removeWidget(self.gap)
                self.gap.deleteLater()
                self.gap = None
                self.strip.insertWidget(2, self.status, 1)
        self.drawer.setFixedHeight(138 if small else 150)
        self.picker.setFixedWidth(120 if small or tight else 190)

    def close_drawer(self):
        self.reveal(False)
        self.results.emit([])

    def showing(self):
        return not self.drawer.isHidden()

    def say(self, text, color=MUTED):
        self.status.paint(color)
        self.status.setText(text)
        self.status.setToolTip(text)

    def reset(self):
        self.version += 1
        self.reply = None
        self.port = ""
        self.output.clear()
        self.reveal(False)
        self.details.setChecked(False)
        self.details.setEnabled(False)
        self.copy.setEnabled(False)
        self.picker.fill([("Result", None)])
        self.picker.setEnabled(False)
        if self.task:
            self.stop()
        else:
            self.say("")
        self.results.emit([])

    def choose(self):
        def show(rows):
            takes = [Item(f"{stamp(row['started'])}   ·   {row.get('preset') or 'Unprocessed'}   ·   {row['status']}",
                          sub=[[Item(name, lambda item=row, field=key: self.load(item[field], history=True))
                                for name, key in (("Original words", "raw"), ("Saved result", "text"))]])
                     for row in rows]
            self.page.popup([[Item("Use example phrase", lambda: self.load(SAMPLE)),
                              Item("Clear input", lambda: self.load(""))],
                             [Item("Load a recent take", header=True), *takes] if takes else []],
                            self.history.mapToGlobal(self.history.rect().topLeft()), above=True)
        self.page.run(self.page.session.history.recent, show)

    def load(self, text, *, history=False):
        self.input.setText(" ".join(text.split()) if "\n" in text else text)
        self.full, self.from_history = (text if "\n" in text else ""), history
        self.input.setCursorPosition(0)
        if history:
            self.page.shell.notify("Copied from History. Run test sends this text through the open file.", GOLD)

    def elapsed(self):
        self.say(f"Running {self.name}  ·  {monotonic()-self.began:.1f} s", SKY)
        self.page.shell.notify(self.status.text(), SKY, 1500)

    def run(self, root, path, draft, linked=None):
        if self.task:
            return
        self.reset()
        version = self.version
        text = self.text()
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
                self.page.shell.notify("Test stopped. No result stored.", GOLD)
                return
            self.reply = reply
            events = reply["events"]
            names = list(dict.fromkeys(event["name"] for event in events))
            self.picker.fill([("Result", None), *((name, name) for name in names)])
            self.picker.setEnabled(bool(names))
            self.details.setEnabled(True)
            self.reveal(True)
            self.results.emit(events)
            self.display()
            count = len(reply["values"])
            results = f"{count} result{'s' if count != 1 else ''}"
            doc = self.page.doc
            whole = doc is not None and doc.graph and path == doc.path
            # What ran comes first, because the end of the line is what a narrow pane cuts. One node of a
            # graph returns a value and pastes nothing, which says nothing about the graph around it.
            if whole:
                effect = (f"would paste {results}" if reply["delivery"] is not None else
                          "returned nothing" if not count else f"returned {results}, asks for no paste")
                what = "Whole graph"
            else:
                effect = "returned nothing" if not count else f"returned {results}"
                what = f"{path.stem} only"
            self.say(f"{what}  ·  {effect}  ·  {monotonic()-self.began:.2f} s  ·  nothing was pasted", MINT)

        def finish():
            self.task = None
            self.timer.stop()
            self.go.show()
            self.cancel.hide()
            self.history.setEnabled(True)
            self.input.setReadOnly(False)

        def failed(error):
            self.reveal(True)
            self.output.setPlaceholderText("The test did not finish.")
            self.say(error, RED)
            self.page.shell.warn(error)

        self.page.run(lambda: task.run(evaluate, root, path, text, draft, linked), done,
                      failed=failed, finally_=finish, finish_on_close=True)

    def stop(self):
        if self.task:
            self.task.cancel()
            self.cancel.setEnabled(False)
            self.page.shell.notify("Stopping…", GOLD)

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
