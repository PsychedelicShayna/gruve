"""Review an outside change without publishing either version."""
from PySide6.QtWidgets import QPlainTextEdit

from .arrange import Draft, detail, title
from .theme import Button, GOLD, box, caption, label, line, note
from .ui import Page


def describe(draft):
    rows = []
    for i, step in enumerate(draft.steps, 1):
        role = "   ·   Final action" if draft.action(step) else ""
        rows.append(f"{i:02}   {title(step)}{role}")
        if step["type"] in ("luna", "file", "preset"):
            rows.append("     " + detail(step, draft.doc))
        for field in ("text", "find", "replace"):
            if field in step:
                rows.append(f"     {field} = {step[field]!r}")
    return "\n".join(rows) or "No steps"


def keep(draft, current):
    result = Draft(current)
    for step in draft.steps:
        try:
            if draft.action(step) != result.action(step):
                raise ValueError(f"{title(step)} changed its delivery behavior. Remove it before keeping your order.")
        except StopIteration:
            raise ValueError(f"{title(step)} is missing. Remove it from the draft or restore it first.") from None
    result.change(draft.steps.copy(), "recognition")
    return result


class Compare(Page):
    title = "Filter Studio   /   Outside changes"
    width_hint = 920
    height_hint = 705
    hint = "Esc returns without changing the draft. Nothing is written from this page."

    def __init__(self, shell, timeline, doc):
        super().__init__(shell)
        self.timeline = timeline
        self.on_disk = Draft(doc)
        self.body.addWidget(label("Review the pipeline versions", 21, weight=500))
        self.body.addWidget(note("A step, linked pipeline or library file changed. The lists can match even "
                                 "when script contents differ. Both choices keep the files now on disk."))
        columns = line()
        for header, draft in (("Your unsaved steps", timeline.draft), ("On disk", self.on_disk)):
            column = box(vertical=True)
            column.addWidget(caption(header))
            content = QPlainTextEdit()
            content.setAccessibleName(header)
            content.setReadOnly(True)
            content.setPlainText(describe(draft))
            content.setMinimumHeight(277)
            column.addWidget(content)
            columns.addLayout(column, 1)
        self.body.addLayout(columns)
        self.initial = self.keep_button = Button("Keep my steps", self.keep_mine, "primary")
        try:
            self.proposed = keep(timeline.draft, doc)
        except ValueError as exc:
            self.body.addWidget(note(str(exc), GOLD))
            self.keep_button.setEnabled(False)
        self.body.addWidget(note("Keeping your steps replaces the order and text settings in the draft. "
                                 "Review linked scripts before saving again."))
        self.body.addLayout(line(Button("Back", shell.back, "link"), None,
                                 Button("Use disk version", self.take_disk), self.keep_button))

    def keep_mine(self):
        self.choose(self.proposed)

    def take_disk(self):
        if self.confirm("Discard your draft?", "This loads the saved order and text settings."):
            self.choose(self.on_disk)

    def choose(self, draft):
        self.timeline.draft = draft
        self.timeline.load_error = ""
        self.timeline.compare.hide()
        self.shell.back()
