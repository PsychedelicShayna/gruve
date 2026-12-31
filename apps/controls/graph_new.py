"""The New post-processor sheet, the Clone dialog, and the preview before loose files move into folders.

Each names the real folders and files before anything is written.
"""
from PySide6.QtCore import Qt
from PySide6.QtGui import QColor
from PySide6.QtWidgets import (
    QButtonGroup, QCheckBox, QDialog, QDoubleSpinBox, QFrame, QLineEdit, QRadioButton, QScrollArea,
    QSizePolicy, QTreeWidget, QTreeWidgetItem, QWidget,
)

from ...post import migrate, studio
from ...nodes import store
from ...nodes.spec import NodeProblem
from ...post import files as post_files
from ...shape.filters import stages
from .graph_code import file_icon
from .theme import (
    INK, MUTED, RED, VIOLET, Button, Elided, box, caption, font, glyph_icon, label, line, rule,
)

# Key: title, source for the first function, what it does, and the files beside the graph.
STARTS = {
    "visual": ("Nodes and wires", None, "Drag nodes, connect them, set them in a sidebar. No code.", ()),
    "blank": ("Blank function", "from gruve.post import Transcript\n\n\ndef process(said: Transcript) -> Transcript:\n    return said\n",
              "Passes text through until you edit it.", ("edit.py",)),
    "tidy": ("Tidy spaces", studio.STARTER, "Collapses repeated spaces and line breaks.", ("edit.py",)),
    "model": ("Rewrite text · OpenAI", studio.NEW_MODEL, "One model call with a prompt file.",
              ("edit.py", "system-prompt.md")),
    "score": ("Decision score · OpenAI", studio.NEW_SCORE, "Keeps your words, adds a question probability.",
              ("edit.py",)),
    "race": ("First usable reply · Luna or Haiku", None, "Two model calls race. Both may be billed.",
             ("luna.py", "haiku.py", "clean.md")),
}
NAMES = {"visual": "untitled", "blank": "untitled", "tidy": "tidy-words", "model": "rewrite-text", "score": "decision-score",
         "race": "first-clean-reply"}
# A dialog belongs to the window, not to the page. The page is a scroll area, and the theme makes every
# child of a scroll area's child transparent, which took the fill from a dialog's own buttons.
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
        self.rows = column = box(self, vertical=True, gap=1, margin=(11, 7, 11, 8))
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
        self.rows.setContentsMargins(11, 3 if small else 7, 11, 4 if small else 8)

    def mark(self, chosen):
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
        # A short window has no room for the Creates box, so one line above the buttons says the same.
        self.brief = Elided("", 12, MUTED, mode=Qt.ElideRight)
        self.hint = Button("Or describe it in Chat", page.describe_in_chat, "link",
                           name="Describe it in Chat instead")
        self.hint.setFont(font(12, 500))
        self.hint.setToolTip("Open Chat and let a model draft the folder. You review it before anything is saved.")
        # The two buttons never move: they are docked under the form, which scrolls if it must.
        dock = QWidget()
        bottom = box(dock, vertical=True, gap=0)
        bottom.addWidget(rule())
        self.above = line(self.brief)
        bottom.addLayout(self.above)
        foot = line(self.hint, None, self.cancel, self.create, gap=10)
        foot.setContentsMargins(16, 9, 16, 10)
        bottom.addLayout(foot)
        sheet.layout().addWidget(dock)
        self.docked = True

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.arrange()

    def arrange(self):
        """Two columns, or one in a small window, where a line above the buttons stands in for the Creates box."""
        small = self.page.small()
        self.side.setVisible(not small)
        self.side.setFixedWidth(282)
        self.middle.setContentsMargins(*((16, 12, 16, 10) if small else (24, 26, 24, 24)))
        self.brief.setVisible(small)
        self.above.setContentsMargins(29, 8 if small else 0, 16, 0)  # Its first letter stands over the link's.
        for option in self.options.values():
            option.compact(small)

    def start(self):
        chosen = self.group.checkedButton()
        return next((key for key, option in self.options.items() if option.radio is chosen), "blank")

    def begin(self):
        self.fallback.setChecked(False)
        self.options["visual"].radio.setChecked(True)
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
        base = start.partition(":")[2] if start.startswith("example:") else NAMES[start]
        self.proposed = studio.unique(self.page.root, base, "").name
        self.name.setText(self.proposed)

    def contents(self):
        """The files beside the graph, as (name, role) pairs."""
        start = self.start()
        if start.startswith("example:"):
            try:
                folder = studio.EXAMPLES / start.partition(":")[2]
                return sorted(((p.name, "node" if p.suffix == ".py" else "prompt") for p in folder.iterdir()
                               if p.is_file() and not p.name.startswith(".") and p.name != post_files.ENTRY),
                              key=lambda pair: (pair[1] != "node", pair[0]))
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
        self.timeout.setVisible(start == "race")
        self.delay.setEnabled(self.fallback.isChecked())
        while self.files.count():
            row = self.files.takeAt(0)
            while row.layout() and row.layout().count():
                if widget := row.layout().takeAt(0).widget():
                    widget.deleteLater()
        graph = stages.DRAWING if start == "visual" else post_files.ENTRY
        rows = [(None, f"presets/{name or '…'}/", "folder"), (page.root / graph, graph, "graph")]
        rows += [(page.root / item, item, role) for item, role in self.contents()]
        for path, title, role in rows:
            picture = label("")
            picture.setPixmap((file_icon(path) if path else glyph_icon("graph", VIOLET, 16)).pixmap(16, 16))
            text = Elided(title, 13, weight=600 if path is None else 400)
            text.setToolTip(title)
            row = line(picture, (text, 1), label("" if path is None else role, 12, MUTED), gap=9)
            row.setContentsMargins(0 if path is None else 18, 0, 0, 0)
            self.files.addLayout(row)
        self.creates = [title for _, title, _ in rows]
        inside = self.creates[1:]
        self.brief.setText(f"Creates {name or '…'}/ with " + (", ".join(inside[:-1]) + " and " + inside[-1]
                                                             if len(inside) > 1 else inside[0]))
        try:
            studio.project_folder(page.root, page.root, name)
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

        def make():
            if start == "visual":
                try:
                    return store.create(page.root, name).path
                except NodeProblem as error:
                    raise ValueError(str(error)) from None
            if start.startswith("example:"):
                return studio.example_copy(home, name, start.partition(":")[2])
            return studio.make_processor(home, name, source=STARTS[start][1], race=start == "race",
                                         fallback=fallback if start == "race" else None).path

        def done(path):
            page.created(path, name)
            if start.startswith("example:") and not page.bench.text():
                page.bench.load(studio.DEMOS[start.partition(":")[2]][1])

        page.run(make, lambda path: page.safe(lambda: done(path)), failed=lambda error: self.explain(error, RED),
                 change="New post-processor", finish_on_close=True)


class Clone(QDialog):
    """One question: what the copy is called. The copy gets its own files, so the original is untouched."""

    def __init__(self, page, origin):
        super().__init__(page.window())
        self.page, self.origin = page, origin
        self.setWindowTitle(f"GRUVE · Clone {origin.name}")
        self.setObjectName("shell")
        self.setFixedWidth(440)
        body = box(self, vertical=True, gap=10, margin=20)
        title = Elided(f"Clone {origin.name}", 16, weight=700)
        title.setToolTip(origin.name)
        body.addWidget(title)
        self.name = QLineEdit(studio.unique(page.root, (origin.stem if origin.is_file() else origin.name) + "-copy",
                                            "").name)
        self.name.setAccessibleName("Name of the copy")
        self.name.setMaxLength(150)
        self.name.setFont(font(13))
        self.name.setFixedHeight(30)
        self.name.textChanged.connect(self.check)
        body.addWidget(self.name)
        self.message = label("", 12, MUTED, wrap=True)
        self.message.setMinimumHeight(34)
        self.message.setAlignment(Qt.AlignTop | Qt.AlignLeft)
        body.addWidget(self.message)
        self.go = Button("Clone and open   ↵", self.accept, "primary", name="Clone and open")
        self.go.setDefault(True)
        self.stop = Button("Cancel   Esc", self.reject, name="Cancel")
        for button in (self.go, self.stop):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        body.addLayout(line(None, self.stop, self.go))
        self.name.returnPressed.connect(lambda: self.go.isEnabled() and self.accept())
        self.check()
        self.name.selectAll()

    def check(self, *_):
        name = self.name.text().strip()
        try:
            studio.project_folder(self.page.root, self.page.root, name)
        except (ValueError, OSError) as error:
            self.message.setText(str(error) if name else "Type a name for the copy.")
            self.message.setStyleSheet(f"background:transparent; color:{RED if name else MUTED}")
            self.go.setEnabled(False)
        else:
            self.message.setText(f"Creates presets/{name}/ with a copy of everything that {self.origin.name} uses. "
                                 "Nothing uses it for dictation until you choose it.")
            self.message.setStyleSheet(f"background:transparent; color:{MUTED}")
            self.go.setEnabled(True)

    def run(self):
        """The chosen name, or None."""
        return self.name.text().strip() if self.exec() == QDialog.Accepted and self.go.isEnabled() else None


class Tidy(QDialog):
    """Show what tidying would move. Nothing moves before the button is pressed, and then all of it or none."""

    def __init__(self, page, layouts):
        super().__init__(page.window())
        self.page, self.layouts, self.plan, self.conflicts, self.ready = page, layouts, [], [], False
        self.setWindowTitle("GRUVE · Sort loose files into folders")
        self.setObjectName("shell")
        self.setFixedWidth(780)
        body = box(self, vertical=True, gap=12, margin=20)
        self.heading = label("Sort loose files into folders", 16, weight=700)
        body.addWidget(self.heading)
        self.about = label("", 13, MUTED, wrap=True)
        body.addWidget(self.about)
        # One row for each file: what it is, where it goes and why, in three columns that line up.
        self.steps = QTreeWidget()
        self.steps.setAccessibleName("Planned moves")
        self.steps.setColumnCount(3)
        self.steps.setHeaderLabels(["File", "Goes to", "Why"])
        self.steps.setRootIsDecorated(False)
        self.steps.setFont(font(13))
        self.steps.header().setFont(font(11, 600))
        self.steps.setFocusPolicy(Qt.NoFocus)
        self.steps.setSelectionMode(QTreeWidget.NoSelection)
        self.steps.setTextElideMode(Qt.ElideMiddle)
        self.steps.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.steps.setStyleSheet("""
            QTreeWidget {background:#111822; border:1px solid #2c394b; border-radius:8px; padding:4px;}
            QTreeWidget::item {padding:5px 8px 5px 2px; border:0;}
            QHeaderView {background:#111822; border:0;}
            QHeaderView::section {background:#111822; color:#8f9db1; border:0; padding:5px 8px 5px 6px;}
        """)
        body.addWidget(self.steps)
        self.warning = label("", 13, RED, wrap=True)
        body.addWidget(self.warning)
        self.apply = Button("Move files", self.accept, "primary")
        self.close_button = Button("Cancel   Esc", self.reject, name="Cancel")
        for button in (self.apply, self.close_button):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        body.addLayout(line(None, self.close_button, self.apply))
        self.read()
        for words in (self.about, self.warning):  # A wrapped label asks for too much height until its width is known.
            words.setFixedHeight(words.heightForWidth(740))
        self.adjustSize()

    @staticmethod
    def obstacle(move, root):
        """Why one file cannot move, in words about her files and not about the conversion."""
        folder = move.target.parent.relative_to(root)
        if move.target.exists() or "exists" in move.conflict:
            what = "A graph" if move.kind == "graph" else "A file"
            return f"{what} with this name already exists in {folder}/"
        return move.conflict[:1].upper() + move.conflict[1:]

    def read(self):
        self.apply.setEnabled(False)
        self.warning.hide()
        root = self.page.root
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
        self.rows = []
        for move in moves:
            # The reason a file cannot move is a sentence, so it is written out under the list.
            why = "cannot move" if move.conflict else move.describe(root).partition(" · ")[2]
            words = [str(move.source.relative_to(root)), f"→  {move.target.relative_to(root)}", why]
            row = QTreeWidgetItem(self.steps, words)
            self.rows.append(words)
            for column, text in enumerate(words):
                row.setToolTip(column, text)
                row.setForeground(column, QColor(RED if move.conflict else INK if column < 2 else MUTED))
        if not moves:
            self.heading.setText("No loose files")
            self.about.setText("Every file is already in a folder. Nothing to move.")
            self.steps.hide()
            self.apply.hide()
            self.close_button.setText("Close")
            return
        count = len(moves)
        files = lambda n: "1 file" if n == 1 else f"{n} files"
        # With nothing that uses the files there is nothing to sort by: they go to one folder together.
        unsorted = {move.target.parent for move in moves} if all(m.kind == "unsorted" for m in moves) else set()
        if len(unsorted) == 1:
            self.heading.setText(f"Move {'1 loose file' if count == 1 else f'{count} loose files'} "
                                 f"to {next(iter(unsorted)).relative_to(root)}/")
            self.about.setText("Nothing uses these files, so there is no post-processor to put them with. "
                               "They move together or not at all. Nothing has moved yet.")
        else:
            self.about.setText("Each loose file moves into the folder of what uses it, and the links between files "
                               "are rewritten to match. They move together or not at all. Nothing has moved yet.")
        self.apply.setText(f"Move {files(count)}")
        for column in (0, 1):
            self.steps.resizeColumnToContents(column)
            self.steps.setColumnWidth(column, min(self.steps.columnWidth(column) + 14, 290))
        self.steps.setFixedHeight(min(len(moves), 10) * 30 + 42)  # As tall as its rows, up to ten.
        if self.conflicts:
            many = len(self.conflicts)
            self.reasons = [f"{move.source.relative_to(root)} cannot move. {self.obstacle(move, root)}."
                            for move in self.conflicts]
            self.advice = (("Nothing moves until it can. Rename it or move it in your file manager, "
                            if many == 1 else
                            f"Nothing moves until all {many} can. Rename or move them in your file "
                            "manager, ") + "then sort again.")
            self.warning.setText("\n".join(self.reasons + [self.advice]))
            self.warning.show()
        # A saved file with unsaved edits would be moved or relinked underneath its own draft.
        edited = sorted(d.path.name for d in self.page.docs.values() if d.dirty and not d.pending)
        if edited and not self.conflicts:
            self.warning.setText(f"Save or discard your changes to {edited[0]} first. "
                                 "Sorting rewrites saved files, and an open edit would fall behind.")
            self.warning.show()
        self.ready = not self.conflicts and not edited
        self.apply.setEnabled(self.ready)

    def run(self):
        """Ask, then apply exactly the plan that was shown. Returns how many files moved, or None."""
        if self.exec() != QDialog.Accepted or not self.plan or not self.ready:
            return None
        migrate.apply(self.page.home, self.plan, layouts=self.layouts)
        return len(self.plan)
