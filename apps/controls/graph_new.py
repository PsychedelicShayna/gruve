"""Name the real files before creating anything on disk."""
from PySide6.QtWidgets import QCheckBox, QLineEdit, QSizePolicy, QWidget

from ...post import library, studio
from .graph_canvas import VIOLET
from .graph_files import icon
from .theme import Button, Choice, MUTED, RED, SKY, box, caption, label, line, note, panel, rule

STARTS = {
    "tidy": ("Tidy spaces", studio.STARTER, "Collapse repeated spaces and line breaks into one space."),
    "blank": ("Blank Python function", "def process(value):\n    return value\n", "Pass text through unchanged until you edit the function."),
    "race": ("Race two cleaners · Luna and Haiku", None,
             "Edit both functions and their shared prompt. Run sends the same text to OpenAI and Anthropic. "
             "The first usable answer wins. Both calls may be billed."),
    "score": ("Decision score · OpenAI", studio.NEW_SCORE,
              "Send text to OpenAI and keep the original words. Inspect the question probability with { }."),
    "model": ("Rewrite text · OpenAI", studio.NEW_MODEL,
              "Running this function sends text to OpenAI. You can change the model in Source."),
}


def file_row(layout, kind, role, tint):
    image = label("")
    image.setPixmap(icon(kind).pixmap(19, 19))
    name = label("", 15, tint, 500)
    name.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
    name.role = label(role, 13, MUTED)
    layout.addLayout(line(image, (name, 1), name.role))
    return name


class Create(QWidget):
    def __init__(self, page):
        super().__init__()
        self.page = page
        self.folder, self.use = page.root, None
        outer = box(self)
        outer.addStretch(1)
        center = QWidget()
        center.setMaximumWidth(550)
        outer.addWidget(center, 12)
        outer.addStretch(1)
        content = box(center, vertical=True, gap=12)
        content.addStretch(1)
        content.addWidget(label("New post-processor", 25, weight=600))
        self.name = QLineEdit()
        self.name.setAccessibleName("Post-processor name")
        self.name.setPlaceholderText("Name your post-processor")
        self.name.setMaxLength(150)
        self.name.returnPressed.connect(self.submit)
        content.addWidget(caption("Name"))
        content.addWidget(self.name)
        self.start = Choice("Starting function")
        self.start.fill([(text, kind) for kind, (text, _, _) in STARTS.items()])
        self.start.currentIndexChanged.connect(self.change_start)
        self.name.textChanged.connect(self.preview)
        self.kind = caption("Start with")
        content.addWidget(self.kind)
        content.addWidget(self.start)
        self.description = note("")
        content.addWidget(self.description)
        self.own = QCheckBox("Keep code and state in a new folder")
        self.own.setToolTip("Relative paths in your functions use this folder. Only main.post.py is executable.")
        self.own.toggled.connect(self.preview)
        content.addWidget(self.own)
        sheet = panel(content, (16, 15, 16, 15), gap=12)
        sheet.addWidget(caption("Files in presets"))
        self.entry = file_row(sheet, "Post-processor", "Graph", VIOLET)
        sheet.addWidget(rule())
        self.function = file_row(sheet, "Python", "Function", SKY)
        self.prompt_row = QWidget()
        self.prompt = file_row(box(self.prompt_row, vertical=True), "Markdown", "Shared prompt", SKY)
        sheet.addWidget(self.prompt_row)
        self.message = note("")
        content.addWidget(self.message)
        self.create = Button("Create and edit", self.submit, "primary")
        self.cancel = Button("Cancel", page.cancel_create)
        content.addLayout(line(None, self.cancel, self.create))
        content.addStretch(1)

    def begin(self, folder, use):
        self.folder, self.use = folder, use
        self.own.setVisible(not use and self.folder == self.page.root)
        self.own.blockSignals(True)
        self.own.setChecked(False)
        self.own.blockSignals(False)
        self.start.setVisible(not use)
        self.kind.setVisible(not use)
        self.cancel.setVisible(self.page.doc is not None)
        self.start.blockSignals(True)
        self.start.setCurrentIndex(0)
        self.start.blockSignals(False)
        self.suggest_name()
        self.preview()
        self.name.setFocus()
        self.name.selectAll()

    def change_start(self):
        if self.name.text() == self.proposed:
            self.suggest_name()
        self.preview()

    def race(self):
        return not self.use and self.start.currentData() == "race"

    def grouped(self):
        return self.race() or self.own.isChecked()

    def suggest_name(self):
        base = self.use.stem if self.use else {
            "tidy": "Tidy words", "blank": "Untitled", "score": "Decision score", "model": "Rewrite text",
            "race": "First clean reply",
        }[self.start.currentData()]
        proposed = base
        index = 1
        def taken():
            if self.grouped():
                return (self.page.root / proposed).exists()
            return (self.page.root / (proposed + ".post.py")).exists() or (
                not self.use and (self.folder / (proposed + ".py")).exists())

        while taken():
            index += 1
            proposed = f"{base} {index}"
        self.proposed = proposed
        self.name.setText(proposed)

    def preview(self, *_):
        root = self.page.root
        name = self.name.text().strip().removesuffix(".post.py").removesuffix(".py")
        self.own.setVisible(not self.use and self.folder == root and not self.race())
        self.function.role.setText("Functions" if self.race() else "Function")
        self.prompt_row.setVisible(self.race())
        if self.grouped():
            self.entry.setText(name + "/main.post.py")
            self.function.setText("luna.py, haiku.py" if self.race() else name + "/edit.py")
            self.prompt.setText("clean.md")
        else:
            self.entry.setText(name + ".post.py")
            function = self.use or self.folder / (name + ".py")
            self.function.setText(str(function.relative_to(root)) if function.is_relative_to(root) else "—")
        for widget in (self.entry, self.function):
            widget.setToolTip(widget.text())
        self.description.setText("Link the existing function. Edits affect every graph that uses it." if self.use
                                 else STARTS[self.start.currentData()][2])
        try:
            if not name or name.endswith(".post"):
                raise ValueError("Choose a name without the .post ending.")
            library.destination(root, root, name if self.grouped() else name + ".post.py")
            if not self.use and not self.grouped():
                library.destination(root, self.folder, name + ".py")
        except (ValueError, OSError) as error:
            self.explain(str(error), RED)
            self.create.setEnabled(False)
        else:
            self.explain("Choose Apply in the editor when you want to use it for dictation.", MUTED)
            self.create.setEnabled(True)

    def explain(self, message, tint):
        self.message.setText(message)
        self.message.setStyleSheet(f"color:{tint}")

    def submit(self):
        if not self.create.isEnabled():
            return
        page = self.page
        try:
            name = self.name.text().strip().removesuffix(".post.py").removesuffix(".py")
            source = STARTS[self.start.currentData()][1]
            if self.grouped():
                doc = studio.make_folder(page.home, name, source=source, race=self.race())
            else:
                doc = studio.make_processor(page.home, name, use=self.use, folder=self.folder, source=source)
        except (ValueError, OSError, RecursionError) as error:
            self.explain(str(error), RED)
            return
        page.sidebar.search.clear()
        page.sidebar.tab(0)
        page.refresh()
        page.visit(doc)
        page.session.saved.emit()
        page.shell.notify(f"Created {page.display_name(doc)}", delay=1500)
