"""Try an unsaved filter on typed input in the same isolated runner as the authoring tools."""
from threading import Event

from PySide6.QtWidgets import QPlainTextEdit

from .gallery import plain
from .theme import Button, GOLD, MINT, box, caption, line, note, panel
from ..filter_studio import nodes


class Sample:
    def __init__(self, page):
        self.page = page
        self.running = None
        self.finished = None
        group = panel(page.body, margin=13, gap=9)
        self.status = note("No network, home directory or credentials. Only this script runs.")
        self.button = Button("Run sample", self.run)
        group.addLayout(line(caption("Try the draft"), (self.status, 1), self.button, gap=15))
        self.input, self.output = QPlainTextEdit(), QPlainTextEdit()
        self.input.setPlainText("  Send my notes to the blue folder.  ")
        self.input.setPlaceholderText("Sample input…")
        self.output.setPlaceholderText("Output appears here")
        self.output.setReadOnly(True)
        columns = line(gap=15)
        for name, field in (("Input", self.input), ("Output", self.output)):
            column = box(vertical=True, gap=4)
            column.addWidget(caption(name))
            field.setAccessibleName("Sample " + name.lower())
            field.setFixedHeight(99)
            column.addWidget(field)
            columns.addLayout(column, 1)
        group.addLayout(columns)
        self.input.textChanged.connect(self.reset)
        page.code.document().contentsChange.connect(self.code_changed)

    def code_changed(self, _, removed, added):
        if removed or added:
            self.reset()

    def reset(self):
        self.stop()
        self.output.clear()
        self.status.setStyleSheet("")
        self.status.setText("Isolated sample · No network, home directory or credentials.")

    def stop(self):
        if self.running:
            self.running.set()

    def close(self):
        self.stop()
        if self.finished:
            self.finished.wait(.35)

    def run(self):
        if self.running:
            self.stop()
            return
        if self.page.busy:
            return
        source = self.page.source()
        if source is None:
            return
        text = plain(self.input)
        self.running = cancel = Event()
        self.finished = finished = Event()
        self.button.setText("Stop")
        self.status.setText("Running in isolation…")
        self.output.clear()

        def failed(error):
            self.status.setStyleSheet(f"color:{GOLD}")
            self.status.setText("Stopped" if cancel.is_set() else "Could not run the sample")
            if not cancel.is_set():
                self.output.setPlainText(error)

        def done(result):
            if cancel.is_set():
                failed("Stopped")
                return
            code = result["exit"]
            text = result["output"]
            extra = result["stderr"]
            if result.get("skipped"):
                self.status.setStyleSheet(f"color:{GOLD}")
                self.status.setText("Skipped offline")
                self.output.setPlainText(extra)
                return
            self.status.setStyleSheet(f"color:{GOLD if code or not text.strip() else MINT}")
            self.status.setText(f"Exit {code}" if code else f"Complete · {len(text)} characters"
                                if text.strip() else "Empty output · Falls back to raw words or cancels an action.")
            if extra:
                text += ("\n\n" if text else "") + "Diagnostics\n" + extra
            self.output.setPlainText(text)

        def finish():
            self.running = None
            self.button.setText("Run sample")

        def execute():
            try:
                return nodes.preview(source, text, cancel)
            finally:
                finished.set()

        self.page.run(execute, done, failed=failed, finally_=finish)
