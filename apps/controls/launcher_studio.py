"""Studio's front page. Every pipeline and shared script, what uses it, and what needs repair."""
from dataclasses import replace
from datetime import datetime

from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QInputDialog, QMenu

from .launcher_apply import Owner, active_plan
from .launcher_parts import Watch
from .launcher_rows import ATTENTION, NowNext, Picker, Search, badges, entry
from .launcher_status import disclosure, joined, recording
from .theme import Button, INK, MINT, MUTED, RED, label, line, note, panel
from ...shape.filters import gallery


def uses(row):
    names = row["used_by"]
    return f"Used by {names[0]}" if len(names) == 1 else f"Used by {len(names)} post-processors" if names else ""


def proposed(name):
    """A free-looking name for a copy, with the script's extension kept."""
    stem, dot, suffix = name.rpartition(".")
    return f"{stem}-copy.{suffix}" if dot and stem else f"{name}-copy"


class StudioHome(Owner):
    title = "Studio"
    width_hint = 1180  # The timeline's size, so opening a pipeline doesn't move the window.
    height_hint = 850
    hint = "↑ ↓  Choose     ↵  Open     ⇧↵  Use for dictation     Ctrl ⇧ N  New     F2  Rename"

    def __init__(self, shell, name=None, *, python=False):
        super().__init__(shell)
        self.target, self.python = name, python
        self.rows, self.active, self.trashed, self.loading = {}, None, [], 0
        self.body.setSpacing(10)
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.strip = NowNext()
        self.body.addWidget(self.strip)
        self.initial = self.search = Search("Find a post-processor, script or prompt")
        self.create = Button("+  Post-processor", self.new, name="New post-processor")
        self.body.addLayout(line((self.search, 1), self.create))
        self.picker = Picker("Post-processors and scripts")
        self.picker.setMinimumHeight(150)
        self.body.addWidget(self.picker, 1)
        card = panel(self.body, margin=(16, 11, 16, 12), gap=6)
        self.name = label("", 17, INK, 500)
        self.name.setMinimumWidth(1)
        self.place = label("", 13, MUTED)
        self.place.setMinimumWidth(1)
        self.place.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.about = note()
        card.addLayout(line((self.name, 1), self.place))
        card.addWidget(self.about)
        self.open_button = Button("Open   ↵", self.open_entry, "primary", name="Open")
        self.apply_button = Button("Use for dictation   ⇧↵", self.apply_entry, name="Use for dictation")
        self.more = Button("More   ▾", self.show_more, name="Duplicate, rename or remove")
        card.addLayout(line(self.open_button, self.apply_button, self.more, None))
        self.search.textChanged.connect(self.filter)
        self.search.moved.connect(self.picker.step)
        for source in (self.search, self.picker):
            source.chosen.connect(lambda second: self.apply_entry() if second else self.open_entry())
        self.picker.currentItemChanged.connect(lambda *_: self.describe())
        self.picker.itemDoubleClicked.connect(lambda _: self.open_entry())
        for key, callback in (("Ctrl+Shift+N", self.new), ("Ctrl+N", self.new), ("F2", self.rename), ("Ctrl+Shift+D", self.duplicate)):
            QShortcut(QKeySequence(key), self, activated=callback, context=Qt.WidgetWithChildrenShortcut)
        # Delete edits the search text unless the list itself has the focus.
        QShortcut(QKeySequence("Delete"), self.picker, activated=self.trash, context=Qt.WidgetShortcut)
        self.session.changed.connect(lambda _: self.mark())
        self.session.saved.connect(self.reload)
        self.watch = Watch(self, self.reload)
        self.load(name or self.home.preset())

    # The library

    def load(self, selection=None):
        self.wanted = selection or self.picker.name()
        self.reload()

    def reload(self):
        if self.departed:
            return
        self.loading += 1
        turn, home = self.loading, self.home

        def done(found):
            if turn == self.loading:
                rows, self.active, self.trashed = found
                self.rows = {row["name"]: row for row in rows}
                wanted, self.wanted = self.wanted, None
                self.fill(wanted or self.picker.name())

        self.run(lambda: (gallery.catalog(home), active_plan(home), gallery.trashed(home)), done)

    def fill(self, selected=None):
        terms = self.search.text().casefold().split()
        method = self.home.input_method()
        groups = {"Post-processors": [], "Shared scripts": [], ATTENTION: []}
        for name, row in sorted(self.rows.items(), key=lambda pair: pair[0].casefold()):
            item = entry(row, method)
            item = replace(item, note=uses(row) or item.note)
            if all(word in item.terms for word in terms):
                groups[ATTENTION if item.problem else "Post-processors" if item.folder else "Shared scripts"].append(item)
        self.picker.show_entries([part for title, items in groups.items() if items for part in (title, *items)], selected)
        self.mark()
        self.describe()

    def filter(self, *_):
        self.fill(self.picker.name())

    def mark(self):
        take, active = recording(self.session.data), self.home.preset()
        self.strip.show_state(take, active, self.active,
                              problem="" if self.active or not self.rows else "Can’t read its steps. Choose another.")
        self.picker.remark(lambda row: dict(marks=tuple(badges(row.name, take, active)),
                                            dot=MINT if row.name == active else ""))

    def describe(self):
        row = self.rows.get(self.picker.name())
        for button in (self.open_button, self.apply_button, self.more):
            button.setEnabled(row is not None)
        if row is None:
            self.name.setText("Nothing matches" if self.rows else "Reading your library…")
            self.place.clear()
            self.about.setText("Clear the search, or create a post-processor with Ctrl+Shift+N." if self.rows else "")
            return
        item = self.picker.entry()
        self.name.setText(row["name"])
        self.place.setText(f"presets/{row['name']}")
        self.apply_button.setEnabled(not row["error"])
        self.open_button.setText("Repair   ↵" if item.problem else "Open   ↵")
        self.open_button.setAccessibleName("Repair" if item.problem else "Open")
        parts = [item.problem + "."] if item.problem else [disclosure(row["step_info"])]
        if row["folder"]:
            files = [part["name"] for part in row["files"]]
            parts.append(f"Holds {joined(files[:4])}{' and more' if len(files) > 4 else ''}." if files else "")
        if row["used_by"]:
            parts.append(f"Also runs inside {joined(row['used_by'][:3])}{' and others' if len(row['used_by']) > 3 else ''}.")
        self.about.setText(" ".join(filter(None, parts)))
        self.about.setStyleSheet(f"background:transparent; color:{RED if item.problem else MUTED}")

    # Actions on the highlighted item

    def shown(self):
        super().shown()
        if self.target:
            name, self.target = self.target, None
            self.edit_named(name, python=self.python)

    def find(self):
        self.search.setFocus()
        self.search.selectAll()

    def open_entry(self):
        if row := self.rows.get(self.picker.name()):
            self.edit_named(row["name"], python=row["kind"] == "python")

    def apply_entry(self):
        if self.apply_button.isEnabled() and (name := self.picker.name()):
            self.apply_named(name)

    def ask_name(self, title, value=""):
        name, ok = QInputDialog.getText(self, title, "Name", text=value)
        return name if ok else None

    def change(self, task, done, **kwargs):
        def finished(value):
            self.session.saved.emit()
            done(value)
        self.run(task, finished, change="Library", **kwargs)

    def new(self):
        if name := self.ask_name("New post-processor"):
            def created(doc):
                self.load(doc["name"])
                if self.shell.current is self:
                    self.edit_named(doc["name"])
            self.change(lambda: gallery.create(self.home, name), created)

    def duplicate(self):
        row = self.rows.get(self.picker.name())
        if row and (name := self.ask_name(f"Duplicate {row['name']}", proposed(row["name"]))):
            self.change(lambda: gallery.duplicate(self.home, row["name"], row["revision"], name),
                        lambda doc: self.moved(doc["name"], f"Created {doc['name']}. It isn’t in use."))

    def rename(self):
        row = self.rows.get(self.picker.name())
        if row and (name := self.ask_name(f"Rename {row['name']}", row["name"])) and name != row["name"]:
            self.change(lambda: gallery.rename(self.home, row["name"], row["revision"], name),
                        lambda doc: self.moved(doc["name"], f"Renamed to {doc['name']}"))

    def trash(self):
        row = self.rows.get(self.picker.name())
        if row and self.confirm(f"Move {row['name']} to Trash?",
                                "Its files stay in Studio’s Trash. You can restore them from More."):
            self.change(lambda: gallery.trash(self.home, row["name"], row["revision"]),
                        lambda receipt: self.moved(None, f"Moved {receipt['name']} to Trash"))

    def restore(self, receipt):
        name = receipt["filename"] or receipt["name"]
        self.change(lambda: gallery.restore(self.home, receipt["id"]),
                    lambda doc: self.moved(doc["name"], f"Restored {name}"))

    def moved(self, name, text):
        self.load(name)
        self.shell.notify(text)

    def show_more(self):
        self.menu().exec(self.more.mapToGlobal(self.more.rect().bottomLeft()))

    def menu(self):
        menu = QMenu(self)
        for text, key, callback in (("Duplicate…", "Ctrl+Shift+D", self.duplicate), ("Rename…", "F2", self.rename),
                                    ("Move to Trash…", "Delete", self.trash)):
            action = menu.addAction(text, callback)
            action.setShortcut(QKeySequence(key))
        menu.addSeparator()
        trash = menu.addMenu("Restore from Trash")
        trash.setEnabled(bool(self.trashed))
        for receipt in self.trashed[:12]:
            name = f"{receipt['name']} / {receipt['filename']}" if receipt["filename"] else receipt["name"]
            when = datetime.fromtimestamp(receipt["removed"]).strftime("%d %b  ·  %H:%M")
            trash.addAction(f"{name}      {when}".replace("&", "&&"), lambda r=receipt: self.restore(r))
        return menu
