"""The New post-processor sheet, and the preview before loose files are tidied into folders.

Both name the real folders and files before anything is written.
"""
from PySide6.QtCore import Qt
from PySide6.QtGui import QColor
from PySide6.QtWidgets import (
    QButtonGroup, QCheckBox, QDialog, QDoubleSpinBox, QFrame, QLineEdit, QListWidget, QListWidgetItem,
    QBoxLayout, QRadioButton, QScrollArea, QSizePolicy, QWidget,
)

from ...post import migrate, studio
from ...post import files as post_files
from .graph_code import file_icon
from .theme import (
    GOLD, MUTED, RED, STYLE, Button, Choice, box, caption, font, glyph_icon, label, line, rule,
)

# Key: title, source for the first function, what it does, and the files beside the graph.
STARTS = {
    "blank": ("Blank function", "def process(value):\n    return value\n",
              "Passes text through until you edit it.", ("edit.py",)),
    "tidy": ("Tidy spaces", studio.STARTER, "Collapses repeated spaces and line breaks.", ("edit.py",)),
    "model": ("Rewrite text · OpenAI", studio.NEW_MODEL, "One model call with a prompt file.",
              ("edit.py", "system-prompt.md")),
    "score": ("Decision score · OpenAI", studio.NEW_SCORE, "Keeps your words, adds a question probability.",
              ("edit.py",)),
    "race": ("First usable reply · Luna or Haiku", None, "Two model calls race. Both may be billed.",
             ("luna.py", "haiku.py", "clean.md")),
}
NAMES = {"blank": "untitled", "tidy": "tidy-words", "model": "rewrite-text", "score": "decision-score",
         "race": "first-clean-reply"}
SHEET = """
QFrame#sheet {background:#19212d; border:1px solid #303e51; border-radius:10px;}
QFrame#option {background:transparent; border:1px solid transparent; border-radius:7px;}
QFrame#option[chosen="true"] {background:#1f3a37; border-color:#4b9682;}
QFrame#creates {background:#111822; border:1px solid #2c394b; border-radius:8px;}
QRadioButton {spacing:11px; background:transparent;}
QRadioButton::indicator {width:12px; height:12px; border-radius:7px; border:1px solid #61718a; background:#151d29;}
QRadioButton::indicator:checked {border:4px solid #82e6c1; background:#112a25; width:6px; height:6px;}
QRadioButton::indicator:focus {border-color:#b8caff;}
"""


class Option(QFrame):
    """One starting point: a radio button with a line that says what it makes."""

    def __init__(self, key, title, detail, group):
        super().__init__()
        self.key = key
        self.setObjectName("option")
        self.setCursor(Qt.PointingHandCursor)
        column = box(self, vertical=True, gap=1, margin=(11, 7, 11, 8))
        self.radio = QRadioButton(title)
        self.radio.setFont(font(13, 500))
        self.radio.setAccessibleDescription(detail)
        group.addButton(self.radio)
        self.detail = label(detail, 12, MUTED)
        self.detail.setContentsMargins(25, 0, 0, 0)
        self.detail.setMinimumWidth(1)
        self.detail.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        column.addWidget(self.radio)
        column.addWidget(self.detail)
        self.extra = box(vertical=True, gap=6, margin=(25, 5, 0, 1))
        column.addLayout(self.extra)
        self.radio.toggled.connect(self.mark)

    def compact(self, small):
        self.small = small
        self.detail.setVisible(not small or self.radio.isChecked())

    def mark(self, chosen):
        self.detail.setVisible(chosen or not getattr(self, "small", False))
        self.setProperty("chosen", "true" if chosen else "false")
        self.style().unpolish(self)
        self.style().polish(self)

    def mousePressEvent(self, event):
        self.radio.setChecked(True)
        self.radio.setFocus()


class Create(QWidget):
    def __init__(self, page):
        super().__init__()
        self.page = page
        self.use = None
        self.proposed = ""
        self.setStyleSheet(SHEET)
        outer = box(self, vertical=True, gap=7)
        self.heading = label("New post-processor", 16, weight=700)
        self.heading.setFixedHeight(38)
        outer.addWidget(self.heading)
        sheet = QFrame()
        sheet.setObjectName("sheet")
        outer.addWidget(sheet, 1)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QFrame.NoFrame)
        scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget > QWidget { background:transparent; }")
        box(sheet, vertical=True, gap=0, margin=1).addWidget(scroll, 1)
        inside = QWidget()
        scroll.setWidget(inside)
        self.middle = middle = box(inside, margin=(24, 26, 24, 24))
        middle.addStretch(1)
        center = QWidget()
        center.setMaximumWidth(804)
        middle.addWidget(center, 20)
        middle.addStretch(1)
        whole = box(center, vertical=True, gap=16)
        self.columns = columns = box(gap=24)
        whole.addLayout(columns)
        left = box(vertical=True, gap=7)
        columns.addLayout(left, 1)
        left.addWidget(caption("Name"))
        self.name = QLineEdit()
        self.name.setAccessibleName("Post-processor name")
        self.name.setPlaceholderText("Name the folder")
        self.name.setMaxLength(150)
        self.name.setFont(font(13))
        self.name.setFixedHeight(30)
        self.name.returnPressed.connect(self.submit)
        self.name.textChanged.connect(self.preview)
        left.addWidget(self.name)
        self.message = label("", 12, MUTED, wrap=True)
        left.addWidget(self.message)
        left.addSpacing(8)
        self.kind = caption("Start from")
        left.addWidget(self.kind)
        self.group = QButtonGroup(self)
        self.options = {}
        self.list = QWidget()
        rows = box(self.list, vertical=True, gap=2)
        choices = [(key, title, detail) for key, (title, _, detail, _) in STARTS.items()]
        choices += [("example:" + key, f"Example · {title}", "A finished graph with several functions to read and change.")
                    for key, (title, _) in studio.DEMOS.items()]
        choices.append(("clone", "Clone of an existing post-processor", "Copies every file in the folder."))
        for key, title, detail in choices:
            option = self.options[key] = Option(key, title, detail, self.group)
            rows.addWidget(option)
            option.radio.toggled.connect(lambda on: on and self.change_start())
        left.addWidget(self.list)
        left.addStretch(1)
        # First usable reply can also let the original words through after a delay.
        self.timeout = QWidget()
        self.fallback = QCheckBox("Use my original words if neither replies by")
        self.fallback.setFont(font(12))
        self.fallback.toggled.connect(self.preview)
        self.delay = QDoubleSpinBox()
        self.delay.setFixedWidth(84)
        self.delay.setFont(font(13))
        self.delay.setButtonSymbols(QDoubleSpinBox.NoButtons)
        self.delay.setStyleSheet("""
            QDoubleSpinBox { background:#111822; color:#edf4ff; padding:3px 8px;
                             border:1px solid #465970; border-radius:6px; }
            QDoubleSpinBox:focus { border:1px solid #82e6c1; }
            QDoubleSpinBox:disabled { color:#8994a6; }
        """)
        self.delay.setAccessibleName("Original words after")
        self.delay.setSuffix(" s")
        self.delay.setRange(.05, 60)
        self.delay.setSingleStep(.05)
        self.delay.setValue(.5)
        self.delay.setKeyboardTracking(False)
        box(self.timeout).addLayout(line(self.fallback, self.delay, None))
        self.options["race"].extra.addWidget(self.timeout)
        self.origin = Choice("Post-processor to clone")
        self.origin.setFont(font(13))
        self.origin.setFixedHeight(30)
        self.origin.currentIndexChanged.connect(self.change_start)
        self.options["clone"].extra.addWidget(self.origin)

        self.side = QWidget()
        right = box(self.side, vertical=True, gap=7)
        columns.addWidget(self.side)
        right.addWidget(caption("Creates"))
        creates = QFrame()
        creates.setObjectName("creates")
        self.files = box(creates, vertical=True, gap=7, margin=(14, 12, 12, 12))
        right.addWidget(creates)
        self.note = label("Nothing is used for dictation until you press Use for dictation. "
                          "Unsaved work in other post-processors stays open.", 12, MUTED, wrap=True)
        right.addWidget(self.note)
        right.addStretch(1)
        whole.addStretch(1)
        self.create = Button("Create and open   ↵", self.submit, "primary", name="Create and open")
        self.cancel = Button("Cancel   Esc", page.cancel_create, name="Cancel")
        for button in (self.create, self.cancel):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        hint = label("Or describe it in Chat and let the model draft the folder.", 12, MUTED)
        hint.setMinimumWidth(1)
        hint.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.hint = hint
        self.whole = whole
        self.foot = QWidget()
        box(self.foot).addLayout(line((hint, 1), None, self.cancel, self.create))
        self.line = rule()
        whole.insertWidget(whole.count() - 1, self.line)
        whole.insertWidget(whole.count() - 1, self.foot)
        # In a small window the form scrolls, and the two buttons stay in view under it.
        self.dock = QWidget()
        self.bottom = box(self.dock, vertical=True, gap=0)
        self.bottom.addWidget(rule())
        self.inner = box(margin=(16, 9, 16, 10))
        self.bottom.addLayout(self.inner)
        sheet.layout().addWidget(self.dock)
        self.docked = False
        self.dock.hide()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.arrange()

    def arrange(self):
        """Two columns, or one in a small window, where only the chosen start keeps its description."""
        small = self.page.small()
        self.columns.setDirection(QBoxLayout.TopToBottom if small else QBoxLayout.LeftToRight)
        self.side.setMinimumWidth(0 if small else 282)
        self.side.setMaximumWidth(16777215 if small else 282)
        self.middle.setContentsMargins(*((16, 14, 16, 14) if small else (24, 26, 24, 24)))
        self.hint.setVisible(not small)
        if small != self.docked:
            self.docked = small
            if small:
                self.inner.addWidget(self.foot)
            else:
                self.whole.insertWidget(self.whole.count() - 1, self.foot)
            self.line.setVisible(not small)
            self.dock.setVisible(small)
        self.note.setVisible(not small)
        for option in self.options.values():
            option.compact(small)

    def start(self):
        chosen = self.group.checkedButton()
        return next((key for key, option in self.options.items() if option.radio is chosen), "blank")

    def begin(self, *, use=None, clone=None):
        """A blank sheet, one that wraps a loose function, or one preset to clone a folder."""
        self.use = use
        folders = [(str(path.relative_to(self.page.root)), path) for path in self.page.processors()]
        self.origin.fill(folders, clone)
        self.options["clone"].setVisible(bool(folders))
        self.heading.setText(f"New post-processor from {use.name}" if use else "New post-processor")
        self.kind.setVisible(not use)
        self.list.setVisible(not use)
        self.fallback.setChecked(False)
        self.options["clone" if clone else "blank"].radio.setChecked(True)
        self.suggest_name()
        self.preview()
        self.name.setFocus()
        self.name.selectAll()

    def change_start(self, *_):
        if self.name.text() == self.proposed:
            self.suggest_name()
        self.preview()

    def suggest_name(self):
        start = self.start()
        if self.use:
            base = self.use.stem
        elif start == "clone":
            base = (self.origin.currentData().name + "-copy") if self.origin.currentData() else "copy"
        elif start.startswith("example:"):
            base = start.partition(":")[2]
        else:
            base = NAMES[start]
        self.proposed = studio.unique(self.page.root, base, "").name
        self.name.setText(self.proposed)

    def contents(self):
        """The files beside the graph, as (name, role) pairs."""
        start = self.start()
        if self.use:
            return []
        if start == "clone":
            folder = self.origin.currentData()
            return [(e.path.name, "copy") for e in self.page.items
                    if folder and e.path.parent == folder and e.path.name != post_files.ENTRY and not e.folder]
        if start.startswith("example:"):
            try:
                folder = studio.EXAMPLES / start.partition(":")[2]
                return sorted((p.name, "node" if p.suffix == ".py" else "prompt") for p in folder.iterdir()
                              if p.is_file() and not p.name.startswith(".") and p.name != post_files.ENTRY)
            except OSError:
                return [("the example’s functions", "node")]
        names = list(STARTS[start][3])
        if start == "race" and self.fallback.isChecked():
            names.insert(2, "original.py")
        return [(name, "node" if name.endswith(".py") else "prompt") for name in names]

    def preview(self, *_):
        page = self.page
        name = self.name.text().strip()
        start = self.start()
        self.timeout.setVisible(start == "race" and not self.use)
        self.origin.setVisible(start == "clone" and not self.use)
        self.delay.setEnabled(self.fallback.isChecked())
        while self.files.count():
            row = self.files.takeAt(0)
            while row.layout() and row.layout().count():
                if widget := row.layout().takeAt(0).widget():
                    widget.deleteLater()
        rows = [(None, f"presets/{name or '…'}/", "folder"), (page.root / post_files.ENTRY, post_files.ENTRY, "graph")]
        rows += [(page.root / item, item, role) for item, role in self.contents()]
        if self.use:
            rows.append((self.use, "../" + self.use.name, "linked, stays where it is"))
        for path, title, role in rows:
            picture = label("")
            picture.setPixmap((file_icon(path) if path else glyph_icon("open", GOLD, 16)).pixmap(16, 16))
            text = label(title, 13, weight=600 if path is None else 400)
            text.setMinimumWidth(1)
            text.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
            text.setToolTip(title)
            row = line(picture, (text, 1), label("" if path is None else role, 12, MUTED), gap=9)
            row.setContentsMargins(0 if path is None else 18, 0, 0, 0)
            self.files.addLayout(row)
        self.creates = [title for _, title, _ in rows]
        try:
            studio.project_folder(page.root, page.root, name)
            if start == "clone" and not self.use and not self.origin.currentData():
                raise ValueError("Choose the post-processor to clone.")
        except (ValueError, OSError) as error:
            self.explain(str(error) if name else "Type a name for the folder.", RED if name else MUTED)
            self.create.setEnabled(False)
        else:
            self.explain("The name is the folder. Rename either one later with F2.", MUTED)
            self.create.setEnabled(True)

    def explain(self, message, tint):
        self.message.setText(message)
        self.message.setStyleSheet(f"background:transparent; color:{tint}")

    def submit(self):
        if not self.create.isEnabled() or self.page.busy:
            return
        page, home = self.page, self.page.home
        name, start = self.name.text().strip(), self.start()
        fallback = self.delay.value() if self.fallback.isChecked() else None
        origin = self.origin.currentData()

        def make():
            if self.use:
                return studio.make_processor(home, name, use=self.use).path
            if start == "clone":
                created = studio.duplicate_processor(home, str(origin.relative_to(page.root)), name)
                return page.root / created
            if start.startswith("example:"):
                return studio.example_copy(home, name, start.partition(":")[2])
            return studio.make_processor(home, name, source=STARTS[start][1], race=start == "race",
                                         fallback=fallback if start == "race" else None).path

        def done(path):
            page.sidebar.search.clear()
            page.sidebar.tab("files")
            page.refresh()
            page.open_path(path)
            if start.startswith("example:") and not page.bench.text():
                page.bench.load(studio.DEMOS[start.partition(":")[2]][1])
            page.session.saved.emit()
            page.shell.notify(f"Created presets/{name}/. Nothing uses it for dictation yet.", delay=5000)

        page.run(make, lambda path: page.safe(lambda: done(path)), failed=lambda error: self.explain(error, RED),
                 change="New post-processor", finish_on_close=True)


class Tidy(QDialog):
    """Show what tidying would move. Nothing moves before the button is pressed, and then all of it or none."""

    def __init__(self, page, layouts):
        super().__init__(page)
        self.page, self.layouts, self.plan, self.conflicts, self.ready = page, layouts, [], [], False
        self.setWindowTitle("GRUVE · Tidy up loose files")
        self.setObjectName("shell")
        self.setStyleSheet(STYLE)
        self.setMinimumSize(720, 440)
        body = box(self, vertical=True, gap=12, margin=20)
        body.addWidget(label("Tidy up loose files", 16, weight=700))
        self.about = label("", 13, MUTED, wrap=True)
        body.addWidget(self.about)
        self.steps = QListWidget()
        self.steps.setAccessibleName("Planned moves")
        self.steps.setFont(font(13))
        self.steps.setWordWrap(True)
        self.steps.setFocusPolicy(Qt.NoFocus)
        body.addWidget(self.steps, 1)
        self.warning = label("", 13, RED, wrap=True)
        body.addWidget(self.warning)
        self.apply = Button("Move files", self.accept, "primary")
        self.close_button = Button("Cancel", self.reject)
        for button in (self.apply, self.close_button):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        body.addLayout(line(None, self.close_button, self.apply))
        self.read()

    def read(self):
        self.apply.setEnabled(False)
        self.warning.hide()
        try:
            self.plan = migrate.plan(self.page.home)
        except (OSError, ValueError, RuntimeError) as error:
            self.about.setText(f"Could not plan the move. {error}")
            self.steps.hide()
            self.close_button.setText("Close")
            return
        # What cannot move comes first, because it has to be dealt with before anything moves.
        moves = sorted(self.plan, key=lambda move: not move.conflict)
        self.conflicts = [move for move in moves if move.conflict]
        for move in moves:
            row = QListWidgetItem(move.describe(), self.steps)
            if move.conflict:
                row.setForeground(QColor(RED))
        if not moves:
            self.about.setText("Every file is already in a folder. Nothing to move.")
            self.steps.hide()
            self.close_button.setText("Close")
            return
        count = len(moves)
        self.about.setText("Each loose file moves into a folder, and the links between files are rewritten to match. "
                           "Either all of it happens or none of it. Nothing has moved yet.")
        self.apply.setText(f"Move {count} file{'s' if count != 1 else ''}")
        if self.conflicts:
            many = len(self.conflicts)
            self.warning.setText(f"{many} file{'s' if many != 1 else ''} cannot move yet, shown in red. "
                                 "Fix or rename them in your file manager, then open Tidy up again.")
            self.warning.show()
        # A saved file with unsaved edits would be moved or relinked underneath its own draft.
        edited = sorted(d.path.name for d in self.page.docs.values() if d.dirty and not d.pending)
        if edited and not self.conflicts:
            self.warning.setText(f"Save or discard your changes to {edited[0]} first. "
                                 "Tidying rewrites saved files, and an open edit would fall behind.")
            self.warning.show()
        self.ready = not self.conflicts and not edited
        self.apply.setEnabled(self.ready)

    def run(self):
        """Ask, then apply exactly the plan that was shown. Returns how many files moved, or None."""
        if self.exec() != QDialog.Accepted or not self.plan or not self.ready:
            return None
        migrate.apply(self.page.home, self.plan, layouts=self.layouts)
        return len(self.plan)

