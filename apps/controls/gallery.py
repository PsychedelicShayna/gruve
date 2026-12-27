"""A searchable gallery of installed stages and a safe scratch field for string transforms."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QLineEdit, QListWidget, QListWidgetItem, QPlainTextEdit

from .arrange import TOOLS, title
from .theme import Button, GOLD, MINT, MUTED, caption, label, line, note, panel
from .ui import Page
from ...shape.filters.stages import Transform


def plain(editor):
    # Qt's toPlainText replaces non-breaking spaces with ordinary spaces.
    return editor.document().toRawText().replace("\u2029", "\n").replace("\u2028", "\n")


class Gallery(Page):
    title = "Filter gallery"
    width_hint = 740
    height_hint = 776
    hint = "Enter   Add to draft       Esc   Return to timeline"

    def __init__(self, shell, timeline):
        super().__init__(shell)
        self.timeline = timeline
        self.entries = list(timeline.draft.entries())
        self.body.addLayout(line(label("Add a step", 22, weight=500), None,
                                 Button("Python gallery", self.python)))
        self.initial = self.search = QLineEdit()
        self.search.setPlaceholderText("Search scripts, pipelines, actions or built-in steps…")
        self.search.setAccessibleName("Search gallery")
        self.search.setClearButtonEnabled(True)
        self.body.addWidget(self.search)
        self.options = QListWidget()
        self.options.setAccessibleName("Available steps")
        self.options.setFixedHeight(347)
        self.options.setTextElideMode(Qt.ElideRight)
        self.options.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.body.addWidget(self.options)
        body = panel(self.body, gap=6)
        self.name = label("", 17, MINT, 500, wrap=True)
        self.info = note()
        body.addWidget(self.name)
        body.addWidget(self.info)
        self.add = Button("Add step", self.apply, "primary")
        self.body.addLayout(line((note("Scripts run only when the saved pipeline is used."), 1), self.add))
        self.search.textChanged.connect(self.filter)
        self.options.currentItemChanged.connect(self.describe)
        self.options.itemActivated.connect(lambda _: self.apply())
        self.search.returnPressed.connect(self.apply)
        self.filter()

    def filter(self, *_):
        terms = self.search.text().casefold().split()
        self.options.blockSignals(True)
        self.options.clear()
        def priority(item):
            if terms == ["luna"] and item[1].stage["type"] == "luna":
                return -1  # The installed vim-luna action is a different feature.
            name = title(item[1].stage).casefold()
            return 0 if name == " ".join(terms) else 1 if all(w in name for w in terms) else 2

        for index, row in sorted(enumerate(self.entries), key=priority):
            name = title(row.stage)
            search = f"{name} {row.description} {row.group}".casefold()
            if not all(word in search for word in terms):
                continue
            item = QListWidgetItem(f"{row.group}    /    {name}" + ("    ·    Final action" if row.action else ""))
            item.setData(Qt.UserRole, index)
            item.setForeground(QColor(GOLD if row.action else MINT if row.group != "Built-in" else MUTED))
            self.options.addItem(item)
        self.options.setCurrentRow(0)
        self.options.blockSignals(False)
        self.describe(self.options.currentItem())

    def describe(self, item, *_):
        self.choice = self.entries[item.data(Qt.UserRole)] if item else None
        self.name.setText(title(self.choice.stage) if item else "No matching steps")
        self.info.setText(self.choice.description if item else "Try a shorter search or create a Python filter.")
        duplicate = bool(item and self.choice.action and self.timeline.draft.terminal)
        if duplicate:
            self.info.setText("Remove the existing final action first. A pipeline can have only one.")
        draft = self.timeline.draft
        luna = bool(item and self.choice.stage["type"] == "luna")
        blocked = bool(item and (luna and draft.terminal or self.choice.action and draft.luna))
        if blocked:
            self.info.setText("Luna requires text delivery. It cannot be combined with a final action.")
        self.add.setEnabled(bool(item) and not duplicate and not blocked)
        self.add.setText("Configure Luna" if luna else "Set final action" if item and self.choice.action else "Add step")

    def apply(self):
        if self.add.isEnabled():
            step = self.choice.stage
            self.shell.back()
            if step["type"] == "luna":
                self.timeline.configure_luna()
            else:
                self.timeline.add(step)

    def python(self):
        self.shell.back()
        self.timeline.python()


class Fields(Page):
    title = "Edit step"
    width_hint = 685
    height_hint = 815
    hint = "Only this built-in text operation runs in the preview."

    def __init__(self, shell, stage, accept):
        super().__init__(shell)
        self.original, self.accept = stage, accept
        self.applied = False
        name, description, fields = TOOLS[stage["type"]]
        self.body.addWidget(label(name, 22, weight=500))
        self.body.addWidget(note(description))
        self.fields = {}
        self.rendered = {}
        controls = panel(self.body) if fields else None
        for field in fields:
            editor = QPlainTextEdit()
            editor.setFixedHeight(74)
            editor.setPlainText(stage[field])
            editor.setAccessibleName(field.capitalize())
            editor.setTabChangesFocus(True)
            controls.addWidget(caption("Replace with" if field == "replace" else field))
            controls.addWidget(editor)
            editor.textChanged.connect(self.preview)
            self.fields[field] = editor
            self.rendered[field] = plain(editor)
            if self.initial is None:
                self.initial = editor
        self.sample = QPlainTextEdit()
        if not fields:
            self.initial = self.sample
            self.height_hint = 575
        self.result = QPlainTextEdit()
        self.sample.setPlainText("Please open the blue folder.")
        self.result.setReadOnly(True)
        for field, text in ((self.sample, "Sample text"), (self.result, "Result")):
            field.setAccessibleName(text)
            field.setTabChangesFocus(True)
            field.setFixedHeight(98)
            self.body.addWidget(caption(text))
            self.body.addWidget(field)
        self.apply = Button("Use in draft" if fields else "Back to timeline", self.finish, "primary")
        self.error = note("", GOLD)
        self.body.addLayout(line((self.error, 1), self.apply))
        self.sample.textChanged.connect(self.preview)
        self.preview()

    def stage(self):
        current = {k: plain(e) for k, e in self.fields.items()}
        return {"type": self.original["type"], **{
            k: value if value != self.rendered[k] else self.original[k] for k, value in current.items()}}

    def preview(self):
        step = self.stage()
        message = ""
        if step.get("find") == "":
            message = "Enter the text to find."
        if any(len(v) > 16384 or "\0" in v for v in step.values()):
            message = "Use up to 16,384 characters per field, without nulls."
        self.apply.setEnabled(not message)
        self.error.setText(message)
        sample = plain(self.sample)
        if message:
            result = ""
        elif len(sample) > 16384 or (step["type"] == "replace" and
                                    sample.count(step["find"]) * len(step["replace"]) > 65536):
            result = "Use a shorter sample for the preview."
        else:
            result = Transform(**step).apply(sample)
        self.result.setPlainText(result)

    def finish(self):
        stage = self.stage()
        self.applied = True
        self.shell.back()
        self.accept(stage)

    def can_leave(self):
        return self.applied or self.stage() == self.original or self.confirm(
            "Discard these changes?", "The settings for this step have not been added to the draft.")
