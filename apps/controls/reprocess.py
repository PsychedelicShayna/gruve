"""A scratch copy of a dictation, an explicit destination, and an output to copy."""
from time import monotonic

from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QPlainTextEdit, QTextEdit

from .gallery import plain
from .launcher_status import pipeline_name
from .results import changes, stamp
from .session import Trial
from .theme import Button, Choice, GOLD, MINT, MUTED, RED, caption, label, line, note, panel
from .ui import Page
from ...service import reprocess


def disclosure(plan):
    providers = {"anthropic": "Anthropic", "openai": "OpenAI", "xai": "xAI"}
    steps, warnings = [], []
    for step in plan.info:
        if step["kind"] in ("graph", "function"):
            steps.append("  ·  ".join([step["name"], *step.get("providers", ())]))
            continue
        if step["kind"] in ("provider", "luna"):
            name = providers.get(step["provider"], step["provider"])
            steps.append(f"{name} · {step['model']}")
        else:
            steps.append(step["name"])
    kinds = {item["kind"] for item in plan.info}
    if kinds & {"provider", "luna"}:
        warnings.append("Run sends text to the listed providers. Usage may be billed.")
    if kinds & {"custom", "graph", "function"}:
        warnings.append("Custom scripts run with your permissions. They can send data or act on your desktop.")
    if "luna" in kinds:
        warnings.append("Luna sees only this text.")
    if plan.held:
        warnings.append("Skipped here · " + ", ".join(plan.held))
    return "  →  ".join(steps) or "No text steps to run", " ".join(warnings)


class Reprocess(Page):
    title = "Dictation history   /   Post-processor"
    hint = "This is a copy. GRUVE leaves your history and recording settings alone and skips delivery."
    width_hint = 792
    height_hint = 803

    def __init__(self, shell, row, mode, selection):
        super().__init__(shell)
        self.plan = self.trial = self.output = None
        self.revision = 0
        self.sources = {"Original": row["raw"], "Saved result": row["text"]}
        if selection:
            self.sources["Selection"] = selection
        self.body.addLayout(line(label(stamp(row["started"]), 17, weight=500), None,
                                 label(f"Saved take  ·  {row['status']}", 14, MUTED)))
        source = line(caption("Input"))
        self.sources_ui = {}
        for key in self.sources:
            button = Button(key, lambda item=key: self.choose(item))
            button.setCheckable(True)
            self.sources_ui[key] = button
            source.addWidget(button)
        self.count = label("", 13, MUTED)
        source.addStretch()
        source.addWidget(self.count)
        self.body.addLayout(source)
        self.input = QPlainTextEdit()
        self.input.setAccessibleName("Post-processor input")
        self.input.setTabChangesFocus(True)
        self.input.setMinimumHeight(104)
        self.body.addWidget(self.input, 1)

        options = panel(self.body, margin=13, gap=7)
        self.initial = self.processors = Choice("Post-processor")
        self.reload = Button("Reload", self.refresh, "link")
        self.start = Button("Run", self.submit, "primary")
        self.stop = Button("Cancel", self.cancel, "danger")
        self.stop.hide()
        options.addLayout(line(caption("Post-processor"), (self.processors, 1), self.reload, self.start, self.stop))
        self.description = note()
        self.warning = note("", GOLD)
        options.addWidget(self.description)
        options.addWidget(self.warning)
        self.status = note()
        self.diff = Button("Changes", self.toggle_diff)
        self.diff.setCheckable(True)
        self.copy_output = Button("Copy output", self.copy_result, "primary")
        self.body.addLayout(line(caption("Output"), (self.status, 1), self.diff, self.copy_output))
        self.result = QTextEdit()
        self.result.setReadOnly(True)
        self.result.setAccessibleName("Post-processor output")
        self.result.setMinimumHeight(124)
        self.result.setPlaceholderText("Run to see the new result here.")
        self.body.addWidget(self.result, 1)
        self.timer = QTimer(self, interval=250)
        self.timer.timeout.connect(self.elapsed)
        self.processors.currentIndexChanged.connect(self.review)
        self.input.textChanged.connect(self.changed)
        self.choose("Selection" if selection else "Saved result" if mode == "Result" else "Original")
        self.refresh()

    def choose(self, key):
        for name, button in self.sources_ui.items():
            button.setChecked(name == key)
        self.input.setPlainText(self.sources[key])

    def changed(self):
        self.output = None
        self.result.clear()
        self.status.clear()
        self.diff.setChecked(False)
        self.diff.setEnabled(False)
        self.copy_output.setEnabled(False)
        count = len(plain(self.input))
        self.count.setText(f"{count:,} characters")
        self.start.setEnabled(bool(count and self.plan and self.plan.steps and not self.trial))

    def refresh(self):
        self.revision += 1
        previous = self.processors.currentData()
        home = self.home
        self.plan = None
        self.changed()
        self.processors.setEnabled(False)
        self.description.setText("Reading saved post-processors…")
        self.warning.hide()

        def populate(data):
            names, current = data
            rows = [(pipeline_name(name), name) for name in names]
            choice = previous or current
            if choice not in names:
                rows.insert(0, ("Choose a post-processor…" if names else "No post-processors saved", None))
            self.processors.fill(rows, choice)
            self.processors.setEnabled(bool(names))
            self.review()

        self.run(lambda: (home.processor_names(), home.preset()), populate,
                 failed=self.description.setText, button=self.reload)

    def review(self, *_):
        self.revision += 1
        revision = self.revision
        self.plan = None
        self.changed()
        self.warning.hide()
        home, name = self.home, self.processors.currentData()
        self.description.setText("Reading steps…" if name else "Select a saved post-processor to test it.")
        if not name:
            return

        def show(plan):
            if self.revision != revision:
                return
            self.plan = plan
            steps, warning = disclosure(plan)
            self.description.setText(steps)
            self.warning.setText(warning)
            self.warning.setVisible(bool(warning))
            self.changed()

        def problem(message):
            if self.revision == revision:
                self.description.setText(message)

        self.run(lambda: reprocess.inspect(home, name), show, failed=problem)

    def busy(self, running):
        for control in (self.processors, self.reload, *self.sources_ui.values()):
            control.setEnabled(not running)
        self.input.setReadOnly(running)
        self.start.setVisible(not running)
        self.stop.setVisible(running)
        self.stop.setEnabled(running)
        self.start.setEnabled(not running)

    def submit(self):
        if self.trial or not self.start.isEnabled():
            return
        home, plan, text = self.home, self.plan, plain(self.input)
        self.changed()
        self.trial = job = Trial()
        self.busy(True)
        self.began = monotonic()
        self.elapsed()
        self.timer.start()

        def done(answer):
            if job.cancelled.is_set() or answer is None:
                self.message("Cancelled", GOLD)
                return
            self.output, seconds = answer
            if self.output is None:
                self.message(f"No text output  ·  {seconds:.2f} s", MINT)
                return
            self.result.setPlainText(self.output)
            self.copy_output.setEnabled(True)
            self.diff.setEnabled(max(len(text), len(self.output)) <= 24000)
            self.diff.setToolTip("" if self.diff.isEnabled() else "Compare long results in the two text panes.")
            size = "Unchanged" if text == self.output else f"{len(self.output):,} characters"
            self.message(f"{size}  ·  {seconds:.2f} s", MINT)

        def finish():
            self.timer.stop()
            self.trial = None
            self.busy(False)

        self.run(lambda: job.run(reprocess.process, home, plan, text), done, finally_=finish,
                 failed=lambda reason: self.message(reason, RED), finish_on_close=True)

    def message(self, text, color):
        self.status.setStyleSheet(f"color:{color}")
        self.status.setText(text)

    def elapsed(self):
        self.message(f"Running  ·  {monotonic()-self.began:.1f} s", MUTED)

    def toggle_diff(self):
        if not self.diff.isChecked():
            self.result.setPlainText(self.output)
            return
        output, source = self.output, plain(self.input)

        def show(comparison):
            if not self.diff.isChecked() or self.output is not output:
                return
            rich, count = comparison
            if count is None:
                self.shell.notify("Compare long results in the two text panes.", GOLD)
                self.diff.setChecked(False)
            else:
                self.result.setHtml('<div style="white-space:pre-wrap">' + rich + '</div>')

        self.run(lambda: changes(source, output), show)

    def copy_result(self):
        from ...deliver.desktop import copy_clipboard
        output = self.output
        self.run(lambda: copy_clipboard(output), lambda _: self.shell.notify("Copied output"))

    def cancel(self):
        if self.trial:
            self.timer.stop()
            self.stop.setEnabled(False)
            self.message("Stopping…", GOLD)
            self.trial.cancel()

    def dispose(self):
        self.cancel()
        super().dispose()
