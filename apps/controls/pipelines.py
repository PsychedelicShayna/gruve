"""Choose the pipeline, see which recordings a change reaches, and open its timeline."""
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QInputDialog, QWidget

from .launcher_apply import COMMAND, Decision, Owner, active_plan
from .launcher_parts import Watch
from .launcher_rows import Entry, NowNext, Picker, Search, Switch, badges, entry
from .launcher_status import delivery_name, listener_busy, pipeline_name, recording
from .theme import Button, Choice, GOLD, MINT, box, caption, label, line
from ...shape.filters import gallery

__all__ = ("COMMAND", "Pipelines", "delivery_name", "listener_busy", "pipeline_name")


class Pipelines(Owner):
    title = "Pipeline"
    width_hint = 660
    height_hint = 768
    hint = "↑ ↓  Choose     ↵  Apply     ⇧↵  Next recording only     Ctrl O  Edit"

    def __init__(self, shell, name=None):
        super().__init__(shell)
        self.rows, self.active, self.loading = {}, None, 0
        self.unavailable = None
        self.picked_method = None  # Chosen here for unprocessed words. It waits for Apply.
        self.body.setSpacing(9)
        self.body.setAlignment(Qt.AlignmentFlag(0))
        self.strip = NowNext()
        self.body.addWidget(self.strip)
        self.initial = self.search = Search("Find a pipeline or script")
        self.process = Switch("Process my words")
        self.process.setAccessibleDescription("Off delivers your words as recognized. Apply confirms the change.")
        words = label("Process my words", 14)
        words.setBuddy(self.process)
        self.body.addLayout(line((self.search, 1), words, self.process, gap=10))
        self.picker = Picker("Pipelines")
        self.picker.setMinimumHeight(128)
        self.body.addWidget(self.picker, 1)
        self.decision = Decision(self, self.editor, self.explain)
        self.use, self.edit = self.decision.use, self.decision.edit
        self.edit.setToolTip("Change its steps, or how every pipeline delivers your words")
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
        self.create = Button("+  New", self.new, name="New pipeline")
        self.open_studio = Button("Studio   ›", self.studio_home, "link", name="Open Studio")
        self.body.addLayout(line((self.raw, 1), self.create, self.open_studio, gap=10))
        self.fill_methods()
        for key, callback in (("Ctrl+O", self.editor), ("Ctrl+N", self.new)):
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
        """Folders first, then scripts that also run on their own. A folder's name proves nothing."""
        names = self.home.preset_names()
        return sorted(names, key=lambda n: (not self.is_folder(n), n.casefold()))

    def is_folder(self, name):
        row = self.rows.get(name)
        return row["folder"] if row else Path(self.home.presets / name).is_dir()

    def load(self, selection):
        """Show a selection without applying it. None means processing off."""
        names = self.home.preset_names()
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
        folders, scripts = [], []
        if self.unavailable:
            folders.append(Entry(self.unavailable, problem="In use, but no longer in this library. Choose another."))
        method = self.home.input_method()
        for name in self.names():
            row = self.rows.get(name)
            item = entry(row, method) if row else Entry(name, steps="…", terms=name.casefold(), folder=self.is_folder(name))
            if all(word in item.terms or word in item.name.casefold() for word in terms):
                (folders if item.folder else scripts).append(item)
        rows = folders + (["Scripts on their own", *scripts] if scripts else [])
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

        self.run(lambda: (gallery.catalog(home), active_plan(home)), done)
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
        if name is None and not self.picker.off:
            self.decision.choose(None)
            self.decision.problem = "No pipeline matches. Clear the search or create one."
            self.decision.refresh()
            return
        self.decision.choose(name, self.picked_method)

    def explain(self, message):
        """Name the broken step when the library knows it."""
        row = self.rows.get(self.picker.currentData())
        problem = next(filter(None, row["problems"]), "") if row else ""
        return f"{problem}. Edit the timeline to repair it." if problem else message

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
            self.edit_named(name)

    def studio_home(self):
        from .launcher_studio import StudioHome
        self.shell.open(StudioHome)

    def new(self):
        name, ok = QInputDialog.getText(self, "New pipeline", "Pipeline name")
        if ok:
            self.run(lambda: gallery.create(self.home, name), lambda doc: self.created(doc["name"]))

    def created(self, name):
        self.load(name)
        if self.shell.current is self:
            self.editor()
