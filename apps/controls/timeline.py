"""One pipeline on the clock of a recording. Showing or editing it never runs a step."""
from dataclasses import replace as changed

from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QApplication, QFrame, QScrollArea, QSizePolicy, QWidget

from . import gallery, timeline_timing as timing
from .arrange import Draft, TOOLS, count, facts, inner_step, read
from .gallery import Fields, Gallery
from .luna import capture_details
from .pipelines import delivery_name, listener_busy
from .recognize import MODES, Recognize, preferences
from .results import single
from .theme import Button, GOLD, MINT, MUTED, RED, SKY, box as layout, label, line
from .timeline_art import Chip, VIOLET, forms, full
from .timeline_inspector import Inspector, model_rows, small
from .tracks import END, SETTING, STEP, Track, Tracks, seconds
from .ui import Page
from ..filter_studio import nodes
from ...core.engines import AFTER_STOP, SEGMENTED, PROVIDERS
from ...hear.envelope import checked
from ...shape.filters.stages import Luna

# A tuple says the same thing in fewer words for a narrower window.
DELIVERY = {"ctrl-shift-v": ("Ctrl + Shift + V into the focused window", "Ctrl + Shift + V"),
            "ctrl-v": ("Ctrl + V into the focused window", "Ctrl + V"),
            "type": ("Typed into the focused window", "Typed")}
SHARED = "Same for every pipeline", "Every pipeline"


class Timeline(Page):
    width_hint = 1180
    height_hint = 850
    hint = "↑ ↓  Select     ↵  Open     A  Add     Alt ↑ ↓  Move     Del  Remove     Ctrl K  Gallery     Ctrl S  Save"
    details = True  # The chosen layout stays for every timeline in this window.

    def __init__(self, shell, name, owner, *, python=False, parent=None):
        super().__init__(shell)
        self.name, self.owner = name, owner
        self.open_python = python
        self.parent_timeline = parent or (shell.current if isinstance(shell.current, Timeline) else None)
        self.title = "Filter Studio   /   " + "   /   ".join(single(n, 34) for n in self.path())
        self.draft = None
        self.library = {}
        self.route = self.last_engine = None
        self.loading = self.pending = self.publishing = False
        self.link_changed = self.external_open = False
        self.load_error = ""
        self.reading = 0
        self.compact = self.browsing = False
        self.wanted = None
        self.later = QTimer(self)
        self.later.setSingleShot(True)
        self.later.timeout.connect(self.follow)

        self.body.setAlignment(Qt.Alignment())
        self.body.setSpacing(9)
        self.heading = label(single(name, 60), 21, weight=500)
        self.heading.setMinimumWidth(1)
        self.used, self.badge = Chip(), Chip("Loading…")
        self.browse = Button("Gallery", self.toggle_gallery)
        self.browse.setCheckable(True)
        self.browse.hide()
        self.compare = Button("Compare", self.check_version)
        self.compare.hide()
        self.undo = Button("Undo", self.restore)
        self.redo = Button("Redo", lambda: self.restore(True))
        self.apply = Button("Apply", self.apply_pipeline)
        self.commit = Button("Save", self.save, "primary")
        self.undo.setToolTip("Ctrl Z")
        self.redo.setToolTip("Ctrl Shift Z")
        self.apply.setToolTip("Ctrl ↵")
        self.commit.setToolTip("Ctrl S")
        self.body.addLayout(line(self.browse, self.heading, self.used, self.badge, None, self.compare, self.undo,
                                 self.redo, self.apply, self.commit))
        self.info = label("", 13, MUTED)
        self.info.setMinimumWidth(1)
        self.reload = Button("Reload", self.reset, "link")
        self.web_button = Button("Web editor  ↗", self.web, "link")
        for button in (self.reload, self.web_button):
            small(button)
        self.body.addLayout(line((self.info, 1), self.reload, self.web_button, gap=2))

        self.chart = Tracks()
        self.initial = self.chart
        self.inspector = Inspector(self)
        self.gallery = Gallery(self)
        self.search = self.gallery.search
        self.new = self.gallery.new
        self.edit, self.up, self.down, self.remove = (
            self.inspector.edit, self.inspector.up, self.inspector.down, self.inspector.remove)
        main = QWidget()
        self.column = layout(main, vertical=True, gap=11, margin=(0, 0, 1, 0))
        self.column.addWidget(self.chart)
        self.column.addWidget(self.inspector, 1)
        self.main = QScrollArea()
        self.main.setWidgetResizable(True)
        self.main.setFrameShape(QFrame.NoFrame)
        self.main.setFocusPolicy(Qt.NoFocus)
        self.main.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.main.setWidget(main)
        self.main.setMinimumHeight(150)
        for part in (self.main, self.gallery):
            part.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        body = line(self.gallery, (self.main, 1), gap=11)
        self.body.addLayout(body, 1)
        self.inspector.fold_to(Timeline.details)

        self.chart.currentRowChanged.connect(self.selected)
        self.chart.activated.connect(self.open_step)
        self.chart.adding.connect(lambda: self.find(adding=True))
        self.chart.removing.connect(self.drop)
        for keys, callback in ((("Ctrl+S",), self.save), (("Alt+Up",), lambda: self.move_by(-1)),
                               (("Alt+Down",), lambda: self.move_by(1)), (("Ctrl+Z",), self.restore),
                               (("Ctrl+Shift+Z", "Ctrl+Y"), lambda: self.restore(True)), (("F6",), self.next_pane),
                               (("Ctrl+Return", "Ctrl+Enter"), self.apply_pipeline), (("F9",), self.toggle_details)):
            for key in keys:
                shortcut = QShortcut(QKeySequence(key), self)
                shortcut.setContext(Qt.WidgetWithChildrenShortcut)
                shortcut.activated.connect(callback)
        self.session.changed.connect(self.status)
        self.session.results.connect(self.results)
        self.session.saved.connect(self.settings_saved)
        QApplication.instance().applicationStateChanged.connect(self.activated)
        self.enable(False)
        self.load()

    def path(self):
        names, page = [self.name], self.parent_timeline
        while page:
            names.insert(0, page.name)
            page = page.parent_timeline
        return names

    @property
    def picker(self):
        return self.owner

    @property
    def editable(self):
        return self.draft is not None and not self.loading and not self.pending

    @property
    def showing(self):
        return self.shell.current is self

    # Layout

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.arrange()

    def arrange(self):
        """The Gallery stays open where it fits. A low window has one scroll bar for the chart and its details."""
        width, height = self.viewport().width(), self.viewport().height()
        self.compact, beside = width < 940, width >= 760
        self.browse.setVisible(self.compact)
        self.browse.setChecked(self.browsing)
        self.gallery.setFixedWidth(max(1, width-10) if not beside else 264 if self.compact else 272)
        self.gallery.setVisible(not self.compact or self.browsing)
        self.main.setVisible(beside or not self.browsing)
        above = sum(self.body.itemAt(i).sizeHint().height() + self.body.spacing() for i in range(2)) + 5
        low = self.chart.settle(height - above - self.column.spacing() - self.inspector.least)
        self.inspector.settle(low)
        self.gallery.settle(height - above)

    def toggle_gallery(self):
        if self.browsing:
            self.close_gallery()
        else:
            self.find()

    def close_gallery(self):
        """Back to the timeline. A wide window keeps the Gallery beside it."""
        self.browsing = False
        self.arrange()
        self.chart.setFocus()

    def toggle_details(self):
        Timeline.details = not self.inspector.open
        self.inspector.fold_to(Timeline.details)
        self.arrange()
        self.reveal(self.inspector if Timeline.details else None)

    def reveal(self, widget=None):
        """Keep the selected row or its details in sight, once the new sizes are known."""
        self.wanted = widget
        self.later.start(0)

    def follow(self):
        target = self.wanted or self.chart.focusProxy()
        if self.chart.whole and target:
            self.main.ensureWidgetVisible(target, 0, 14)

    def selected(self, *_):
        self.inspect()
        self.reveal()

    def find(self, *, adding=False):
        if not self.editable:
            return
        self.browsing = True
        self.arrange()
        self.gallery.find(adding=adding)

    def next_pane(self):
        """Timeline, details, Gallery, then the timeline again."""
        focus = QApplication.focusWidget()
        if focus and self.chart.isAncestorOf(focus) and self.inspector.open:
            if self.inspector.focus_page():
                return
            first = next((b for b in (self.edit, self.remove, self.up) if b.isVisible() and b.isEnabled()), None)
            if first:
                first.setFocus()
                return
        if focus and self.gallery.isAncestorOf(focus):
            self.close_gallery()
        else:
            self.find()

    def shown(self):
        super().shown()
        if self.link_changed and self.draft:
            self.link_changed = False
            self.refresh(own=True)
        elif self.draft:
            self.redraw(self.chart.key)
            self.try_python()

    # Reading

    def enable(self, on):
        for button in (self.commit, self.apply, self.edit, self.up, self.down, self.remove, self.undo, self.redo,
                       self.new):
            button.setEnabled(on)

    def status(self, data):
        if self.editable and self.showing:
            if data.get("engine") != self.last_engine:
                self.redraw(self.chart.key)
            else:
                self.controls()

    def results(self, *_):
        if self.editable and self.showing:
            self.redraw(self.chart.key)

    def try_python(self):
        if self.open_python and self.editable and self.showing:
            self.open_python = False
            scripts = list(nodes.scripts(self.draft.doc))
            self.python(next((item for item in self.draft.steps if item in scripts), None))

    def activated(self, state):
        if (state == Qt.ApplicationActive and self.external_open and self.showing
                and self.editable and not self.draft.dirty):
            self.load()

    def settings_saved(self):
        """Another page saved. Applying a pipeline changes its stamp, but not its steps."""
        if self.draft and not self.publishing and not self.pending and not self.loading:
            self.refresh()

    def library_changed(self):
        parent = self.parent_timeline
        while parent:
            parent.link_changed = True
            parent = parent.parent_timeline
        picker = getattr(self.owner, "picker", None)
        self.publishing = True
        try:
            self.owner.load(picker.currentData() if hasattr(picker, "currentData") else self.path()[0])
            self.session.saved.emit()
        finally:
            self.publishing = False

    def check_version(self):
        self.load(review=True)

    def load(self, *, review=False):
        if self.loading or self.pending:
            return
        old_key = self.chart.key
        self.loading = True
        self.reading += 1
        self.inner.setEnabled(False)
        self.enable(False)
        self.badge.say("Loading…")

        def loaded(found):
            doc, library = found
            changed = self.draft and self.draft.doc.get("revision") != doc["revision"]
            self.library = library
            if changed:
                self.library_changed()
            if review and self.draft and self.draft.dirty:
                from .conflict import Compare
                self.shell.open(Compare, self, doc)
                return
            self.show_draft(Draft(doc), old_key)

        def failed(error):
            self.load_error = error
            self.badge.say("Reload failed" if self.draft else "Load failed", RED)
            self.info.setText(error)
            self.info.setToolTip(error)

        def finish():
            self.loading = False
            self.inner.setEnabled(True)
            if self.draft:
                self.inspect()
                if self.showing:
                    self.chart.setFocus()
                    self.try_python()

        self.run(lambda: read(self.home, self.name), loaded, failed=failed, finally_=finish)

    def show_draft(self, draft, key=None):
        self.draft = draft
        self.load_error = ""
        self.compare.hide()
        self.redraw(key if key is not None else int(bool(draft.luna)) if len(draft.steps) > bool(draft.luna) else "empty")

    def refresh(self, *, own=False):
        """Read the library again without disturbing an unsaved draft.

        A linked script or pipeline saved from this window belongs to the
        draft. An outside change of the saved order still needs Compare.
        """
        self.reading += 1
        serial, draft = self.reading, self.draft

        def loaded(found):
            if serial != self.reading or self.draft is not draft or self.pending or self.loading:
                return
            doc, library = found
            self.library = library
            same = doc["stages"] == draft.doc["stages"]
            if same and (own or not draft.dirty or doc["revision"] == draft.doc["revision"]):
                draft.doc = doc
            elif not draft.dirty:
                self.show_draft(Draft(doc), self.chart.key)
                return
            elif not same:
                self.compare.show()
            self.redraw(self.chart.key)
            self.try_python()

        self.run(lambda: read(self.home, self.name), loaded, failed=lambda _: self.compare.show())

    def reset(self):
        if self.can_leave():
            self.load()

    def can_leave(self):
        if self.pending:
            self.shell.notify("Finishing the save…")
            return False
        return not self.draft or not self.draft.dirty or self.confirm(
            f"Discard your changes to {self.name}?", "Changes to the order and steps will be lost. Saved files stay on disk.")

    # Saving

    def consent(self, draft):
        """Everything the next recording would newly send or run. None if there is nothing to approve."""
        doc, notices, allow = draft.doc, [], {}
        if draft.luna and doc["stages"][:1] != [draft.luna]:
            step = draft.luna
            notices.append(Luna(step["mode"], step["repairs"], step["context"]).disclosure())
            if step["mode"] == "preview":
                notices.append("Its edits show in a separate window, even when Words on screen is off.")
                allow["separate_preview"] = True
            allow["allow_luna"] = True
        before, after = ({s for step in steps for s in facts(step, doc, self.library).sends}
                         for steps in (doc["stages"], draft.steps))
        if added := sorted(after - before):
            notices.append(f"A step sends your words to {' and '.join(added)}, using your key. Usage may be billed.")
        ending = draft.steps[-1] if draft.terminal else None
        if bool(ending) != bool(doc.get("action")) or ending and ending != (doc["stages"] or [None])[-1]:
            notices.append(f"{ending['name']} runs at the end instead of pasting. The command decides what happens."
                           if ending else "The final command no longer runs. Your words are pasted instead.")
            allow["allow_action"] = True
        return notices, allow

    def save(self, then=None):
        if not self.editable or not self.commit.isEnabled():
            return
        draft = self.draft
        notices, allow = self.consent(draft)
        if notices and draft.doc["active"]:
            notices.append("This pipeline is in use, so this starts with your next recording.")
            if not self.confirm("Save these changes to the pipeline in use?", " ".join(notices)):
                return
        if not self.editable or self.draft is not draft:
            self.shell.warn("The timeline changed. Check the current steps before saving.")
            return
        if listener_busy(self.session.data):
            self.shell.warn("Wait for pending listener phrases before saving.")
            return
        self.pending = True
        self.reading += 1
        self.inner.setEnabled(False)

        def applied(doc):
            draft.doc = doc
            self.library[self.name] = {**self.library.get(self.name, {}), **doc}
            self.show_draft(Draft(doc), self.chart.key)
            self.library_changed()
            self.shell.notify(f"Saved {self.name}" + (" · Your next recording uses it" if doc["active"] else ""))

        def failed(message):
            self.compare.show()
            self.shell.warn(message)

        def finish():
            self.pending = False
            self.inner.setEnabled(True)
            self.inspect()
            if self.showing:
                self.chart.setFocus()
                if not self.draft.dirty:
                    self.refresh(own=True)
                    if then:
                        then()

        self.run(lambda: draft.save(self.home, **allow), applied, failed=failed, finally_=finish)

    def apply_pipeline(self):
        """Choose this pipeline for dictation. The launcher asks for consent and reports where it landed."""
        switch = getattr(self.owner, "apply_named", None)
        if not self.editable:
            return
        if not callable(switch):
            self.shell.warn("Apply this pipeline from the launcher.")
        elif self.draft.dirty:
            self.save(then=self.apply_pipeline)
        elif self.draft.doc["selected"]:
            self.shell.notify("Already in use")
        else:
            switch(self.name)

    # Drawing

    def speech(self):
        """Read the current recognizer settings. They are shared, so they are never numbered."""
        self.last_engine = self.session.data.get("engine")
        self.route, self.listener = capture_details(self.last_engine, self.shell.protocols)
        route = self.route
        self.live = bool(route and route.words_during_capture)
        self.per_phrase = self.listener and self.last_engine != "parakeet"
        provider = PROVIDERS[route.provider] if route else self.last_engine or "Recorder offline"
        mode = self.mode = route.mode if route else "Custom" if self.last_engine else "Start it to record"
        self.gates = "The recorder uses the capture settings of this engine."
        if mode in MODES:
            try:
                preference = preferences(route, self.home.root)
                options = preference.options if mode == SEGMENTED else preference
                self.gates = ("Voice detection off" if options.detector == "off" else
                              f"{options.detector.capitalize()} voice detection")
                self.gates += ", " + ("no volume floor" if options.floor_db is None else f"volume floor {options.floor_db} dB")
                if options.band_percent:
                    self.gates += f", voice band {options.band_percent}%"
                if mode == SEGMENTED:
                    self.gates += f". Looks for a pause after {preference.soft} s and cuts by {preference.hard} s"
                elif mode != AFTER_STOP:
                    self.gates = "Streams the whole recording without cutting it"
            except (ValueError, OSError) as exc:
                self.gates = str(exc)
        when = "segments" if mode == SEGMENTED else "during"
        words = {SEGMENTED: "Recognized in parts as you speak",
                 AFTER_STOP: ("Recognized after you stop", "After you stop", "Later")}.get(mode, ("Words as you speak", "Live words"))
        return Track("speech", "Speech to text", f"{provider} · {mode}", words, when, MINT, SETTING, "speech",
                     note=SHARED, link="Settings", tip=self.gates, wire="start")

    def words_lane(self):
        on = (self.home.root/"show-words").exists()
        block = "Off" if not on else ("Shown as you speak", "Shown") if self.live else ("No live words from this model", "No live words")
        return Track("words", "Words on screen", "On" if on else "Off", block, "during" if on and self.live else "off",
                     MINT if on and self.live else MUTED, SETTING, "words", note=SHARED, link="Change", wire="pass",
                     tip="Shows recognized words in an overlay. It never changes what is pasted.")

    def luna_lane(self):
        """Off is a complete answer here. Nothing on this row may read like a command that works."""
        draft = self.draft
        step, first = draft.luna, "Step 1" if len(draft.steps) > int(bool(draft.luna)) else "Deliver"
        mode = step["mode"] if step else None
        approved = draft.doc["stages"][:1] == [step] and (
            not draft.doc["active"] or draft.doc.get("separate_preview", False))
        shown = (self.home.root/"show-words").exists()
        kept = f"{first} gets what you said", f"{first}: as you said it"
        when, block, note, tone = "off", "Off", kept, MUTED
        if draft.terminal:
            note = "Not with a final command", "No final command"
        elif mode and self.listener:
            block, note = ("Cannot run here", "Cannot run"), ("Your recognizer sends whole phrases", "Needs another recognizer")
        elif mode == "preview" and draft.doc["active"] and not approved and not shown:
            block, tone = ("Waiting for your OK", "Not approved"), GOLD
            note = "Nothing is sent until you approve", "Nothing is sent yet"
        elif mode:
            when, tone = "during" if self.live else "after", VIOLET
            verb = "Shows" if mode == "preview" else "Edits"
            block = f"{verb} {'as you speak' if self.live else 'when you stop'}", verb
            if mode == "apply":
                note = f"{first} gets the edited words", f"{first}: edited words"
        return Track("luna", "Luna", "Only in this pipeline", block, when, tone, SETTING, "luna", note=note,
                     link="Change" if step else "Why" if draft.terminal else "Set up", strong=mode == "apply" and when != "off", wire="pass",
                     tip="A setting, not a step. While it is on, OpenAI makes the changes that you ask Luna for."
                     if when != "off" else "Luna is off for this pipeline, so OpenAI gets nothing from it.")

    def settings(self):
        """The three settings. The wire starts at the one that hands the words to step 1."""
        self.lane = speech = self.speech()
        words, luna = self.words_lane(), self.luna_lane()
        if luna.strong and not self.per_phrase and luna.when == "during":
            speech, words, luna = changed(speech, wire=""), changed(words, wire=""), changed(luna, wire="start")
        elif luna.when == "after":
            luna = changed(luna, wire="join" if luna.strong else "pass")
        return [speech, words, luna]

    def lanes(self):
        draft, lanes = self.draft, self.settings()
        phase = "phrase" if self.per_phrase else "after"
        times, self.total = timing.last_run(draft, self.name, self.library, self.session.entries)
        offset, total = int(bool(draft.luna)), sum(t or 0 for t in times)
        for index in range(offset, len(draft.steps)):
            fact = facts(draft.steps[index], draft.doc, self.library)
            ending = draft.terminal and index == len(draft.steps)-1
            lanes.append(Track(
                index, fact.titles, fact.subtitles, tuple(single(text, 160) for text in forms(fact.block)), phase,
                GOLD if ending else SKY if fact.kind == "pipeline" else VIOLET, END if ending else STEP, fact.icon,
                index-offset+1, wire="end" if ending else "join", time=seconds(times[index]),
                share=(times[index] or 0)/total if total else 0, problem=fact.problem, tip=full(fact.block), strong=ending))
        if len(draft.steps) == offset:
            lanes.append(Track("empty", "No steps yet", ("Your words are delivered as recognized", "Delivered as recognized"),
                               "+  Add your first step", "off", SKY, icon="add", wire="join"))
        if not draft.terminal:
            method = self.home.input_method() or "Unset"
            lanes.append(Track("delivery", "Deliver", SHARED, DELIVERY.get(method, delivery_name(method)),
                               phase, MINT, END, "deliver", wire="end", strong=True))
        return lanes

    def levels(self):
        rows = self.session.entries
        hidden = (self.home.root/"hide-last-preview").exists()
        clip = checked(rows[0].get("clip")) if rows and not hidden else None
        return clip["peaks"] if clip else []

    def redraw(self, key):
        draft, moved = self.draft, key != self.chart.key
        lanes = self.lanes()
        order = "on each phrase" if self.per_phrase else "in this order"
        self.chart.show_tracks(lanes, key, peaks=self.levels(), phrases=self.per_phrase, order=order,
                               total=f"Last run {seconds(self.total)}" if self.total is not None else "")
        self.gallery.show_items(gallery.items(draft, self.name, self.library, set(self.path())), self.name)
        self.inspect()
        self.arrange()
        if moved:
            self.reveal()

    def place(self):
        """Where Add would put a step, in the numbers on screen."""
        if not self.draft:
            return ""
        offset = int(bool(self.draft.luna))
        last = len(self.draft.steps) - offset - int(self.draft.terminal)
        key = self.chart.key
        after = min(last, key-offset+1) if isinstance(key, int) else last
        return f"after step {after}" if after else "as step 1"

    def controls(self):
        if not self.editable:
            return
        draft, doc = self.draft, self.draft.doc
        blocked = listener_busy(self.session.data)
        self.commit.setEnabled(draft.dirty and not blocked)
        self.undo.setEnabled(bool(draft.undo_stack))
        self.redo.setEnabled(bool(draft.redo_stack))
        self.new.setEnabled(True)
        self.apply.setVisible(callable(getattr(self.owner, "apply_named", None)) and not doc["selected"])
        self.apply.setText("Save and apply" if draft.dirty else "Apply")
        self.apply.setEnabled(not blocked and not doc.get("error"))
        self.used.say("In use" if doc["active"] else "", MINT,
                      "In use" if doc["selected"] else "In use through another pipeline" if doc["active"] else "")
        self.badge.say(*(("Reload failed", RED) if self.load_error else ("Needs repair", RED)
                         if any(facts(s, doc, self.library).problem for s in draft.steps) else
                         ("Edited", GOLD) if draft.dirty else ("Saved", MUTED)))
        others = [n for n in doc.get("used_by", ()) if n != self.name]
        parts = [f"presets/{self.name}"]
        if self.load_error:
            parts = [self.load_error]
        elif blocked:
            parts.append("Wait for the listener to finish before saving")
        elif draft.dirty:
            parts.append(f"{count(draft.changes, 'change')} not saved" +
                         (". Saving changes your next recording" if doc["active"] else ""))
        elif others:
            parts.append(f"Linked from {', '.join(others[:3])}" + (f" and {len(others)-3} more" if len(others) > 3 else ""))
        elif doc["active"]:
            parts.append("Your next recording uses it")
        self.info.setText("   ·   ".join(parts))
        self.info.setToolTip(self.info.text())

    # The selected row

    def step_rows(self, step, fact):
        doc, rows = self.draft.doc, []
        own = step["type"] == "file"
        name = step.get("name", "")
        if fact.kind == "tool":
            fields = {"find": "Find", "replace": "Replace with", "text": "Text"}
            return [(fields[k], v or "(nothing)") for k, v in step.items() if k in fields] or [
                ("What it does", TOOLS[step["type"]][1])]
        if fact.kind == "pipeline":
            if fact.row:
                inside = (f"{i}   {inner_step(info)}" for i, info in enumerate(fact.row["step_info"], 1))
                rows.append(("Steps", "\n".join(inside) or "No steps yet"))
                if len(fact.row["used_by"]) > 1:
                    rows.append(("Used by", ", ".join(fact.row["used_by"])))
            rows.append(("Linked", "Changes inside it also affect this pipeline. Remove only takes it out of this one."))
            return rows
        if fact.model:
            rows += model_rows(fact.model)
        else:
            what = {"python": "A Python script", "action": "A command that ends the pipeline"}.get(fact.kind, "A program")
            mention = next((e.get("mentions") for e in doc.get("entries", ()) if own and e["name"] == name), None)
            rows.append(("What it is", what + (f" that mentions {mention}" if mention else "") +
                         ". GRUVE cannot tell what it sends or where."))
        holder = self.name if own else name
        entries = doc.get("entries", ()) if own else fact.row["files"] if fact.row else ()
        wanted = next((e.get("prompt") for e in entries if e["name"] == name), None)
        prompt = next((e for e in entries if e["kind"] == "prompt" and wanted in (None, e["name"])), None)
        if prompt:
            rows.append(("Prompt", prompt["name"], "Edit prompt", lambda: self.open_file(holder, prompt["name"])))
        where = f"presets/{self.name}/{name}. Only this pipeline owns it" if own else (
            f"presets/{name}. Shared, used by {', '.join(fact.row['used_by'])}" if fact.row and fact.row["used_by"]
            else f"presets/{name}. Shared")
        rows.append(("File", where))
        return rows

    def inspect(self, *_):
        key, draft = self.chart.key, self.draft
        if not self.editable or key is None:
            return
        self.controls()
        inspector = self.inspector
        if isinstance(key, int) and key < len(draft.steps):
            step, offset = draft.steps[key], int(bool(draft.luna))
            fact = facts(step, draft.doc, self.library)
            action = draft.action(step)
            opens = {"tool": "Edit text" if TOOLS.get(step["type"], ("", "", {}))[2] else "Try it",
                     "pipeline": "Open pipeline", "python": "Edit script"}.get(fact.kind, "")
            if fact.problem and fact.kind != "pipeline" or draft.missing(step):
                opens = ""
            rows = [] if draft.missing(step) else self.step_rows(step, fact)
            if note := timing.outcome(self.session.entries, self.name, step, self.library):
                rows.append(("Last run", note))
            inspector.step(step, fact, rows, number=key-offset+1, total=len(draft.steps)-offset,
                           up=key > offset and not action, down=key < len(draft.steps)-1-int(draft.terminal), opens=opens)
        elif key == "speech":
            route = self.route
            rows = [("Model", route.model)] if route else []
            rows += [("Microphone", self.gates), ("Words", "Arrive while you speak" if self.live else "Arrive after you stop")]
            inspector.setting(inspector.facts, kind="Setting   ·   Same for every pipeline", name=full(self.lane.subtitle),
                              icon="speech", opens="Speech settings", tone=MINT, rows=rows)
        elif key == "words":
            on = (self.home.root/"show-words").exists()
            inspector.words.show_state(on, self.live, bool(draft.luna))
            inspector.setting(inspector.words, kind="Setting   ·   Same for every pipeline", name="Words on screen",
                              icon="words", tone=MINT if on else MUTED)
        elif key == "luna":
            step = draft.luna
            doc = draft.doc
            approved = doc["stages"][:1] == [step] and doc["active"] and doc.get("separate_preview", False)
            inspector.luna.show_step(step, live=self.live, listener=self.listener, terminal=draft.terminal,
                                     words=(self.home.root/"show-words").exists(), approved=approved)
            inspector.setting(inspector.luna, kind="Setting   ·   Only in this pipeline", name="Luna", icon="luna",
                              tone=VIOLET if step else MUTED)
        elif key == "empty":
            inspector.setting(inspector.facts, kind="Steps", name="No steps yet", icon="add", tone=SKY, opens="Add a step",
                              description="Your words are delivered as recognized. Add a script, a linked pipeline or a "
                                          "built-in text step from the Gallery.")
        else:
            method = self.home.input_method() or "Unset"
            inspector.deliver.show_state(self.home.input_names(), method)
            inspector.setting(inspector.deliver, kind="Setting   ·   Same for every pipeline", name="Deliver", icon="deliver",
                              tone=MINT)
        self.gallery.describe()

    def open_step(self):
        """Enter opens what is selected. It never adds, applies or saves."""
        if not self.editable:
            return
        key = self.chart.key
        if key == "speech":
            self.shell.open(Recognize, "Provider")
        elif key == "empty":
            self.find(adding=True)
        elif isinstance(key, int):
            step = self.draft.steps[key]
            if self.draft.missing(step):
                self.shell.warn("This step is missing. Remove it, or restore its file.")
            elif step["type"] in TOOLS:
                draft = self.draft
                self.shell.open(Fields, step, lambda new: self.replace(draft, key, new))
            elif step in nodes.scripts(self.draft.doc):
                self.python(step)
            elif step["type"] == "preset" and (row := self.library.get(step["name"])) and row["kind"] == "pipeline":
                self.open_pipeline(step["name"])
            else:
                self.shell.notify("This program can run here, but its source is edited outside Studio.", GOLD)
        else:
            if not self.inspector.open:
                self.toggle_details()
            self.reveal(self.inspector)
            self.inspector.focus_page()

    # Opening other documents

    def open_item(self, item):
        """The Open button of a Gallery row."""
        if not self.editable:
            return
        kind, *rest = item.key
        if kind == "luna":
            self.close_gallery()
            self.chart.select("luna")
            self.open_step()
        elif kind == "entry":
            owner, filename = rest
            step = item.stage
            if step and step in nodes.scripts(self.draft.doc):
                self.python(step)
            else:
                self.open_file(owner, filename)
        elif kind == "preset":
            row = self.library.get(rest[0], {})
            if row.get("kind") == "pipeline":
                self.open_pipeline(rest[0])
            else:
                self.open_file(rest[0], rest[0])

    def open_pipeline(self, name):
        """A linked pipeline is its own document. This draft waits behind it, unsaved edits included."""
        if name in self.path():
            self.shell.notify(f"{name} is already open behind this page.", GOLD)
            return
        self.shell.open(Timeline, name, self.owner, parent=self)

    def open_file(self, owner, filename):
        from .python_editor import PythonEditor
        if self.editable:
            self.shell.open(PythonEditor, self, None, file=(owner, filename))

    def external(self):
        if not self.editable:
            return False
        if self.draft.dirty:
            self.shell.warn("Save or undo this draft before opening the web editor.")
            return False
        self.external_open = True
        return True

    def web(self):
        if self.external():
            self.owner.studio(False, self.name)

    def python(self, step=None):
        from .python_editor import PythonEditor
        if self.editable:
            self.shell.open(PythonEditor, self, step)

    def script_saved(self, draft, result, add):
        """The script page saved a file, perhaps while it stays open in front of this one. The order is not saved."""
        doc, stage = result["doc"], result["stage"]
        self.library_changed()
        if self.draft is not draft or result["changed"] or doc is None or doc["stages"] != draft.doc["stages"]:
            # Keep the document that this draft was made from, so Save cannot pass over the other change.
            self.compare.show()
            self.shell.warn("Saved. This pipeline also changed elsewhere. Review it with Compare" +
                            (", then add the script from the Gallery." if add else " before you save the steps."))
            return
        draft.doc = doc if "stamp" in doc else {**{k: v for k, v in draft.doc.items() if k not in ("stamp", "references")}, **doc}
        self.load_error = ""
        self.compare.hide()
        if add and stage:
            self.accept(draft, stage)
            self.shell.notify("Script saved · Save the pipeline to use the new step.")
        else:
            self.redraw(self.chart.key)
            if stage:
                self.shell.notify("Saved " + stage["name"])
        self.refresh(own=True)

    # Editing the draft

    def set_words(self, on):
        """Only what is visible. It never changes consent, history or what is pasted."""
        path = self.home.root/"show-words"
        try:
            if on:
                path.touch(mode=0o600)
            else:
                path.unlink(missing_ok=True)
        except OSError as exc:
            self.shell.warn(str(exc))
        else:
            self.shell.notify("Words on screen: " + ("on" if on else "off") + " from your next recording")
        self.redraw(self.chart.key)
        self.publishing = True
        try:
            self.session.saved.emit()
        finally:
            self.publishing = False

    def set_delivery(self, method):
        if listener_busy(self.session.data):
            self.shell.warn("Wait for the listener to finish before changing delivery.")
            return

        def done(_):
            self.redraw(self.chart.key)
            self.library_changed()
            self.shell.notify(f"Every pipeline now delivers with {delivery_name(method)}")
        self.run(lambda: self.home.activate_input(method), done, button=self.inspector.deliver.use,
                 finally_=self.inspector.deliver.check, change="Delivery method")

    def set_luna(self, step):
        if not self.editable:
            return
        key = self.chart.key
        before = int(bool(self.draft.luna))
        try:
            self.draft.set_luna(step, key)
        except ValueError as exc:
            self.shell.warn(str(exc))
        if isinstance(key, int):  # The same step is one place further once Luna is on.
            key += int(bool(self.draft.luna)) - before
        self.redraw(key)

    def add(self, step):
        if not self.editable:
            return
        draft = self.draft
        if step["type"] == "luna":
            self.chart.select("luna")
            self.open_step()
        elif step["type"] in TOOLS and TOOLS[step["type"]][2]:
            self.shell.open(Fields, step, lambda new: self.accept(draft, new))
        else:
            self.accept(draft, step)

    def accept(self, draft, step):
        if not self.editable or self.draft is not draft:
            return
        try:
            key = draft.add(step, self.chart.key)
        except ValueError as exc:
            self.shell.warn(str(exc))
            return
        self.browsing = False
        self.arrange()
        self.redraw(key)
        self.shell.notify(f"Added {facts(step, draft.doc, self.library).title}. Save to keep it.")
        if self.showing:
            self.chart.setFocus()

    def replace(self, draft, key, step):
        if not self.editable or self.draft is not draft:
            return
        draft.replace(key, step)
        self.redraw(key)

    def move_by(self, amount):
        key = self.chart.key
        if isinstance(key, int) and self.editable:
            if (self.up if amount < 0 else self.down).isEnabled():
                self.redraw(self.draft.move(key, amount))

    def drop(self):
        key = self.chart.key
        if self.editable and isinstance(key, int) and key < len(self.draft.steps):
            name = facts(self.draft.steps[key], self.draft.doc, self.library).title
            self.redraw(self.draft.remove(key))
            self.shell.notify(f"Removed {name} from this pipeline. Ctrl Z brings it back.")

    def restore(self, redo=False):
        if self.editable:
            key = self.draft.undo(self.chart.key, redo=redo)
            self.redraw(key if key is not None else "speech")
