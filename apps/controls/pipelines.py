"""Choose the pipeline, see which recordings a change reaches, and open its timeline."""
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QInputDialog, QMenu, QWidget

from .launcher_apply import COMMAND, Decision, Owner, active_plan
from .launcher_parts import Watch
from .launcher_rows import Entry, NowNext, Picker, Search, Switch, badges, entry
from .launcher_status import delivery_name, listener_busy, pipeline_name, recording
from .theme import Button, Choice, GOLD, MINT, box, caption, label, line
from ...shape.filters import gallery
from ...shape.filters.stages import ENTRY

__all__ = ("COMMAND", "Pipelines", "delivery_name", "listener_busy", "pipeline_name")


class Pipelines(Owner):
    title = "Post-processor"
    width_hint = 660
    height_hint = 768
    hint = "↑ ↓  Choose     ↵  Use for dictation     ⇧↵  Start with next recording     Ctrl O  Edit"

    def __init__(self, shell, name=None):
        super().__init__(shell)
        self.rows, self.active, self.loading = {}, None, 0
        self.unavailable = None
        self.picked_method = None  # Chosen here for unprocessed words. It waits for Apply.
        self.body.setSpacing(9)
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.strip = NowNext()
        self.body.addWidget(self.strip)
        self.initial = self.search = Search("Find a post-processor")
        self.process = Switch("Process my words")
        self.process.setAccessibleDescription("Off delivers your words as recognized. Use for dictation confirms the change.")
        words = label("Process my words", 14)
        words.setBuddy(self.process)
        self.body.addLayout(line((self.search, 1), words, self.process, gap=10))
        self.picker = Picker("Post-processors")
        self.picker.setMinimumHeight(116)
        self.body.addWidget(self.picker, 1)
        self.decision = Decision(self, self.editor, self.explain)
        self.use, self.edit = self.decision.use, self.decision.edit
        self.edit.setText("Edit")
        self.edit.setAccessibleName("Edit post-processor")
        self.edit.setToolTip("Open the selected post-processor in Studio")
        self.body.addWidget(self.decision)
        # A pipeline's timeline ends in Deliver, which chooses the method. With processing off there
        # is no timeline to open, so the choice is here.
        self.raw = QWidget()
        self.method = Choice("Delivery method")
        deliver = box(self.raw, gap=10)
        deliver.addWidget(caption("Deliver with"))
        deliver.addWidget(self.method, 1)
        space = self.raw.sizePolicy()
        space.setRetainSizeWhenHidden(True)  # The list keeps its size when the switch moves.
        self.raw.setSizePolicy(space)
        self.create = Button("+  New post-processor", self.new, name="New post-processor")
        self.duplicate = Button("Duplicate…", self.copy_processor, name="Duplicate post-processor")
        self.duplicate.setToolTip("Copy the saved graph, functions and linked prompts into a new folder")
        self.body.addLayout(line((self.raw, 1), self.duplicate, self.create, gap=10))
        self.picker.setContextMenuPolicy(Qt.CustomContextMenu)
        self.picker.customContextMenuRequested.connect(self.context_menu)
        self.fill_methods()
        for key, callback in (("Ctrl+O", self.editor), ("Ctrl+Shift+N", self.new), ("Ctrl+N", self.new)):
            QShortcut(QKeySequence(key), self, activated=callback, context=Qt.WidgetWithChildrenShortcut)
        self.search.textChanged.connect(self.filter)
        self.search.moved.connect(self.picker.step)
        self.search.chosen.connect(self.decision.apply)
        self.picker.chosen.connect(self.decision.apply)
        self.picker.currentItemChanged.connect(lambda *_: self.pick())
        self.process.clicked.connect(self.toggle)
        self.method.currentIndexChanged.connect(lambda _: self.pick_method())
        self.decision.settled.connect(self.describe)
        self.session.changed.connect(self.status)
        self.session.saved.connect(self.reload)
        self.watch = Watch(self, self.sync)
        self.load(name or self.home.preset())

    # The list

    def names(self):
        """The same choices appear here and in History, regardless of storage format."""
        return self.home.processor_names()

    def is_folder(self, name):
        row = self.rows.get(name)
        return row["folder"] if row else Path(self.home.presets / name).is_dir()

    def load(self, selection):
        """Show a selection without applying it. None means processing off."""
        names = self.home.processor_names()
        self.unavailable = selection if selection and selection not in names else None
        self.switch(selection is not None)
        self.fill(selection or self.remembered())
        self.reload(reread=False)
        self.consider()

    def remembered(self):
        """Turning processing back on proposes the pipeline used before."""
        try:
            return (self.home.root / ".last-pipeline").read_text(encoding="utf-8").strip()
        except (OSError, UnicodeError):
            return None

    def fill(self, selected=None):
        terms = self.search.text().casefold().split()
        rows = []
        if self.unavailable:
            rows.append(Entry(self.unavailable, problem="In use, but no longer in this library. Choose another."))
        method = self.home.input_method()
        for name in self.names():
            row = self.rows.get(name)
            item = entry(row, method) if row else Entry(name, steps="…", terms=name.casefold(), folder=self.is_folder(name))
            if all(word in item.terms or word in item.name.casefold() for word in terms):
                rows.append(item)
        self.picker.show_entries(rows, selected)
        self.mark()

    def filter(self, *_):
        before = self.picker.name()
        self.fill(before)
        if self.picker.name() != before:
            self.pick()

    def reload(self, *, reread=True):
        """Read the whole library away from the Qt thread. Names show at once, details follow."""
        self.loading += 1
        turn, home = self.loading, self.home

        def done(found):
            if turn == self.loading:
                rows, self.active = found
                self.rows = {row["name"]: row for row in rows}
                self.fill(self.picker.name())
                if self.decision.problem and self.picker.currentData():
                    self.decision.problem = self.explain(self.decision.problem)
                    self.decision.refresh()
                self.describe()

        self.run(lambda: (gallery.catalog(home, include_graphs=True), active_plan(home)), done)
        if reread and not self.decision.pending:
            self.decision.reread()

    def sync(self):
        """Another program changed the settings folder. Keep her place in the list."""
        if self.departed:
            return
        self.unavailable = self.unavailable if self.unavailable == self.home.preset() else None
        self.fill_methods()
        self.fill(self.picker.name())
        self.reload()

    def mark(self):
        take, active = recording(self.session.data), self.home.preset()
        wanted = self.picker.currentData()

        def change(row):
            marks = badges(row.name, take, active)
            staged = row.name == wanted and row.name != active
            if staged:
                marks.append(("Not applied", GOLD))
            return dict(marks=tuple(marks), staged=staged, dot=MINT if row.name == active else "")

        self.picker.remark(change)
        self.process.staged = self.picker.off != (active is None)
        self.process.update()

    # What she is considering

    def pick(self):
        """Choosing a pipeline turns processing back on in this draft. Apply confirms it."""
        self.toggle(True)

    def toggle(self, on):
        self.switch(on)
        self.consider()

    def switch(self, on):
        """Drop a delivery choice when its control leaves the page. A hidden choice is never applied."""
        self.picker.off = not on
        self.process.setChecked(on)
        self.picked_method = None
        self.fill_methods()

    def fill_methods(self):
        value = self.picked_method or self.home.input_method()
        self.method.fill([(delivery_name(n), n) for n in self.home.input_names()], value)

    def pick_method(self):
        self.picked_method = self.method.currentData()
        self.consider()

    def consider(self):
        name = self.picker.currentData()
        self.mark()
        self.raw.setVisible(self.picker.off)
        self.method.setEnabled(self.picker.off)
        self.edit.setEnabled(bool(name) and name != self.unavailable)
        self.duplicate.setVisible(not self.picker.off)
        self.duplicate.setEnabled(self.edit.isEnabled())
        if name is None and not self.picker.off:
            self.decision.choose(None)
            self.decision.problem = "No post-processor matches. Clear the search or create one."
            self.decision.refresh()
            return
        self.decision.choose(name, self.picked_method)

    def explain(self, message):
        """Name the broken step when the library knows it."""
        row = self.rows.get(self.picker.currentData())
        problem = next(filter(None, row["problems"]), "") if row else ""
        return f"{problem}. Choose Edit to repair it." if problem else message

    def status(self, data):
        self.mark()
        self.describe()

    def describe(self):
        review, take = self.decision.review, recording(self.session.data)
        plan = review.active if review else self.active
        earlier = max(0, len(self.session.data.get("queue") or ()) - 1) if take else 0
        problem = "" if plan or not (review or self.rows) else "Can’t read its steps. Choose another."
        self.strip.show_state(take, self.home.preset(), plan, earlier=earlier, problem=problem)

    def activate(self):
        self.decision.apply()

    # Where to go next

    def shown(self):
        super().shown()
        if not self.loading:
            self.reload()

    def find(self):
        self.search.setFocus()
        self.search.selectAll()

    def editor(self):
        if self.edit.isEnabled() and (name := self.picker.currentData()):
            from .graph_studio import Studio
            graph = (self.home.presets / name / ENTRY).is_file()
            if self.rows.get(name, {}).get("error") and not graph:
                self.edit_named(name)
            else:
                self.shell.open(Studio, name)

    def new(self):
        from .graph_studio import Studio
        self.shell.open(Studio, new=True)

    def context_menu(self, point):
        item = self.picker.itemAt(point)
        if not item:
            return
        self.picker.setCurrentItem(item)
        if self.picker.off:
            self.pick()
        menu = QMenu(self)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        menu.addAction("Edit post-processor", self.editor)
        menu.addAction("Duplicate with functions and prompts…", self.copy_processor)
        menu.popup(self.picker.viewport().mapToGlobal(point))

    def copy_processor(self):
        from ...post import studio
        from .graph_studio import Studio
        owner = self.picker.currentData()
        if not owner:
            return
        title = pipeline_name(owner).rsplit("/", 1)[-1]
        name, ok = QInputDialog.getText(self, "Duplicate post-processor",
                                         "Name for the new folder\nCopies saved Python and linked prompts. "
                                         "Custom paths and state files stay separate.", text=title + "-copy")
        if not ok:
            return

        def done(created):
            self.session.saved.emit()
            self.shell.open(Studio, created)
            self.shell.notify("Independent copy created. Use it for dictation when ready.")

        self.run(lambda: studio.duplicate_processor(self.home, owner, name.strip()), done,
                 change="Duplicate post-processor", finish_on_close=True, button=self.duplicate)
