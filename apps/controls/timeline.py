"""Native processing timeline. Rendering a pipeline must never execute a stage."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QApplication

from .arrange import Draft, TOOLS, detail, luna_defaults, title
from .gallery import Fields, Gallery
from .luna import Settings
from .pipelines import delivery_name, listener_busy
from .recognize import MODES, Recognize, preferences
from .results import duration, single
from .theme import Button, GOLD, MINT, MUTED, SKY, caption, label, line, note, panel
from .tracks import Track, Tracks, VIOLET
from .ui import Page
from ..filter_studio import nodes
from ...core.engines import AFTER_STOP, SEGMENTED, PROVIDERS, RECOGNITION
from ...hear.envelope import checked
from ...shape.filters import chain
from ...shape.filters.stages import Luna


class Timeline(Page):
    title = "Filter Studio   /   Timeline"
    width_hint = 972
    height_hint = 965
    hint = "↑ ↓   Select      Enter   Inspect      Alt ↑ ↓   Reorder      Ctrl Z   Undo      Ctrl S   Save"

    def __init__(self, shell, name, picker, *, python=False):
        super().__init__(shell)
        self.name, self.picker = name, picker
        self.open_python = python
        self.parent_timeline = shell.current if isinstance(shell.current, Timeline) else None
        self.link_changed = False
        self.draft = None
        self.loading = False
        self.load_error = ""
        self.external_open = False
        self.pending = False
        self.last_engine = None
        self.heading = label(single(name, 52), 21, weight=500)
        self.heading.setMinimumWidth(1)
        self.badge = label("Loading…", 14, MINT, 500)
        self.reload = Button("Reload", self.reset, "link")
        self.compare = Button("Compare", self.check_version)
        self.compare.hide()
        self.commit = Button("Save pipeline", self.save, "primary")
        self.body.addLayout(line((self.heading, 1), self.badge, self.compare, self.reload, self.commit))
        self.info = note()
        self.body.addWidget(self.info)
        graph = panel(self.body, margin=(6, 2, 6, 6), gap=0)
        self.initial = self.chart = Tracks()
        graph.addWidget(self.chart.ruler)
        graph.addWidget(self.chart)
        self.chart.currentRowChanged.connect(self.inspect)
        self.chart.itemActivated.connect(lambda _: self.open_step())
        self.gallery = Button("+   Filter gallery", self.add_filter)
        self.new = Button("+   Python", self.python)
        self.luna = Button("+   Luna", self.configure_luna)
        self.undo = Button("Undo", self.restore)
        self.redo = Button("Redo", lambda: self.restore(True))
        self.body.addLayout(line(self.gallery, self.new, self.luna, None, self.undo, self.redo))
        inspect = panel(self.body, gap=9)
        self.kind = caption("Selection")
        inspect.addWidget(self.kind)
        self.name_label = label("", 18, weight=500, wrap=True)
        self.up = Button("↑", lambda: self.move_by(-1), name="Move earlier")
        self.down = Button("↓", lambda: self.move_by(1), name="Move later")
        self.remove = Button("Remove", self.drop, "danger")
        self.edit = Button("Inspect", self.open_step)
        inspect.addLayout(line((self.name_label, 1), self.up, self.down, self.remove, self.edit))
        self.description = note()
        inspect.addWidget(self.description)
        self.footer = note("Changes stay here until saved.")
        self.body.addLayout(line((self.footer, 1), Button("Web editor  ↗", self.web, "link")))
        for key, callback in (("Ctrl+S", self.save), ("Alt+Up", lambda: self.move_by(-1)),
                              ("Alt+Down", lambda: self.move_by(1)), ("Ctrl+Z", self.restore),
                              ("Ctrl+Shift+Z", lambda: self.restore(True))):
            shortcut = QShortcut(QKeySequence(key), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(callback)
        self.session.changed.connect(self.status)
        self.session.results.connect(self.results)
        QApplication.instance().applicationStateChanged.connect(self.activated)
        self.clear()
        self.load()

    def clear(self):
        for button in (self.commit, self.edit, self.up, self.down, self.remove, self.undo,
                       self.redo, self.gallery, self.new, self.luna):
            button.setEnabled(False)

    def status(self, data):
        if self.editable and self.shell.current is self:
            if data.get("engine") != self.last_engine:
                self.redraw(self.chart.key)
            else:
                self.controls()

    def results(self, *_):
        if self.editable and self.shell.current is self:
            self.draw_audio()

    @property
    def editable(self):
        return self.draft is not None and not self.loading and not self.pending

    def shown(self):
        super().shown()
        if self.link_changed and self.draft and not self.draft.dirty:
            self.link_changed = False
            self.load()
        elif self.draft:
            self.redraw(self.chart.key)
            self.try_python()

    def try_python(self):
        if self.open_python and self.editable and self.shell.current is self:
            self.open_python = False
            scripts = list(nodes.scripts(self.draft.doc))
            self.python(next((item for item in self.draft.steps if item in scripts), None))

    def activated(self, state):
        if (state == Qt.ApplicationActive and self.external_open and self.shell.current is self
                and self.editable and not self.draft.dirty):
            self.load()

    def library_changed(self):
        parent = self.parent_timeline
        while parent:
            parent.link_changed = True
            parent = parent.parent_timeline
        self.picker.load(self.picker.picker.currentData())
        self.session.saved.emit()

    def check_version(self):
        self.load(review=True)

    def load(self, *, review=False):
        if self.loading or self.pending:
            return
        old_key = self.chart.key
        self.loading = True
        self.inner.setEnabled(False)
        self.clear()
        self.reload.setEnabled(False)
        self.badge.setText("Loading…")

        def loaded(doc):
            if self.draft and self.draft.doc["revision"] != doc["revision"]:
                self.library_changed()
            if review and self.draft and self.draft.dirty:
                from .conflict import Compare
                self.shell.open(Compare, self, doc)
                return
            self.draft = Draft(doc)
            self.load_error = ""
            self.compare.hide()
            self.redraw(old_key if old_key is not None else 0 if self.draft.steps else "recognition")

        def failed(error):
            self.load_error = error
            self.badge.setText("Load failed")
            self.info.setText(error)

        def finish():
            self.loading = False
            self.inner.setEnabled(True)
            self.reload.setEnabled(True)
            if self.draft:
                self.inspect()
                if self.shell.current is self:
                    self.chart.setFocus()
                    self.try_python()

        self.run(lambda: chain.load(self.home, self.name), loaded, failed=failed, finally_=finish)

    def reset(self):
        if self.can_leave():
            self.load()

    def can_leave(self):
        if self.pending:
            self.shell.notify("Finishing the save…")
            return False
        return not self.draft or not self.draft.dirty or self.confirm(
            "Discard this pipeline draft?", "Changes to the order and steps will be lost. Saved files stay on disk.")

    def save(self):
        if not self.editable or not self.commit.isEnabled():
            return
        draft = self.draft
        if draft.luna and draft.doc["stages"][:1] != [draft.luna]:
            step = draft.luna
            notice = Luna(step["mode"], step["repairs"], step["context"]).disclosure()
            if draft.doc["active"]:
                notice += " This pipeline is active. Changes apply to the next recording."
            if not self.confirm("Save Luna in this pipeline?", notice):
                return
        if draft.terminal and not self.confirm(
                "Save a pipeline with a final action?",
                "Its last command handles delivery. This also affects pipelines that refer to it."):
            return
        if not self.editable or self.draft is not draft:
            self.shell.warn("The timeline changed. Check the current steps before saving.")
            return
        if listener_busy(self.session.data):
            self.shell.warn("Wait for pending listener phrases before saving.")
            return
        self.pending = True
        self.inner.setEnabled(False)

        def applied(doc):
            self.draft = Draft(doc)
            self.load_error = ""
            self.compare.hide()
            self.redraw(self.chart.key)
            self.library_changed()
            self.shell.notify("Saved pipeline · " + self.name)

        def failed(message):
            self.compare.show()
            self.shell.warn(message)

        def finish():
            self.pending = False
            self.inner.setEnabled(True)
            self.inspect()
            if self.shell.current is self:
                self.chart.setFocus()

        self.run(lambda: draft.save(self.home), applied, failed=failed, finally_=finish)

    def draw_audio(self):
        rows = self.session.entries
        hidden = (self.home.root / "hide-last-preview").exists()
        clip = checked(rows[0].get("clip")) if rows and not hidden else None
        self.chart.peaks = clip["peaks"] if clip else []
        self.chart.viewport().update()
        source = f"Levels from last dictation · {duration(clip)}. " if clip else ""
        self.info.setText(self.load_error or source + "Blocks show when the current settings run. Their widths are illustrative.")

    def redraw(self, key):
        draft = self.draft
        self.last_engine = self.session.data.get("engine")
        self.route = route = RECOGNITION.get(self.last_engine)
        provider = PROVIDERS[route.provider] if route else self.last_engine or "Service offline"
        mode = route.mode if route else "Custom" if self.last_engine else "Offline"
        mic, self.gates = "Microphone", "The recorder uses the selected engine’s capture settings."
        if mode in MODES:
            try:
                preference = preferences(route, self.home.root)
                options = preference.options if mode == SEGMENTED else preference
                mic = "VAD off" if options.detector == "off" else options.detector.capitalize() + " VAD"
                self.gates = f"{mic} · Volume floor " + (
                    "off" if options.floor_db is None else f"{options.floor_db} dB")
                self.gates += " · Voice band " + (f"{options.band_percent}%" if options.band_percent else "off")
                if mode == SEGMENTED:
                    self.gates += f". Seek a pause after {preference.soft} s and cut by {preference.hard} s."
                elif mode != AFTER_STOP:
                    mic = "Continuous audio"
                    self.gates = "Streaming keeps the full audio clock. Configure recording limit and timeout."
            except (ValueError, OSError) as exc:
                self.gates = str(exc)
        self.words = (self.home.root / "show-words").exists() and bool(route and route.words_during_capture)
        default = "process" if self.last_engine == "parakeet-classic" else None
        self.per_phrase = (self.last_engine != "parakeet" and
                           self.shell.protocols.get(self.last_engine, default) == "process")
        processing = "phrase" if self.per_phrase else "after"
        when = "segments" if mode == SEGMENTED else "after" if mode == AFTER_STOP else "during"
        state = "Words as you speak" if self.words else "Preview off"
        if not (route and route.words_during_capture):
            state = "No interim words"
        lanes = [
            Track("capture", "Capture", mic, "Microphone", "audio", MINT),
            Track("recognition", "Recognize", f"{provider} · {mode}", mode, when, SKY),
            Track("preview", "Overlay", "Word preview", state, "during" if self.words else "off",
                  MINT if self.words else MUTED),
        ]
        for index, step in enumerate(draft.steps):
            if step["type"] == "luna":
                live = route and route.words_during_capture
                timing = "Check as you speak" if live else "Check final words"
                when = "editing" if live else "after"
                if self.per_phrase or self.last_engine == "parakeet":
                    timing, when = "Unavailable for listener", "off"
                elif step["mode"] == "preview" and not (self.home.root / "show-words").exists():
                    timing, when = "Enable word display", "off"
                lanes.append(Track(index, title(step), "OpenAI", timing, when=when,
                                   color=MUTED if when == "off" else GOLD, tip=detail(step)))
                continue
            action = draft.action(step)
            kind = "Command" if action else "Python" if title(step).endswith(".py") else (
                "Pipeline" if step["type"] == "preset" else "Script" if step["type"] == "file" else "Text")
            lanes.append(Track(index, title(step), kind, "Final action" if action else "Process text",
                               when=processing, color=GOLD if action else VIOLET, tip=detail(step)))
        if not draft.terminal:
            self.method = delivery_name(self.home.input_method() or "Unset")
            order = "Each phrase" if self.per_phrase else "In recording order"
            lanes.append(Track("delivery", "Deliver", order, self.method, when=processing, color=MINT))
        self.draw_audio()
        self.chart.show_tracks(lanes, key, self.chart.peaks)
        height = 501 + 58*min(7, len(lanes))
        resized = self.height_hint != height
        self.height_hint = height
        if self.shell.current is self and resized:
            self.shell.fit(self)
        self.inspect()

    def controls(self):
        if not self.editable:
            return
        blocked = listener_busy(self.session.data)
        self.commit.setEnabled(self.draft.dirty and not blocked and not self.pending)
        self.undo.setEnabled(bool(self.draft.undo_stack))
        self.redo.setEnabled(bool(self.draft.redo_stack))
        self.new.setEnabled(True)
        self.luna.setText("Luna settings" if self.draft.luna else "+   Luna")
        self.luna.setAccessibleName(self.luna.text())
        self.luna.setEnabled(not self.draft.terminal)
        self.luna.setToolTip("Remove the final action to use Luna." if self.draft.terminal else
                             "Choose speech editing options or try an example.")
        self.gallery.setEnabled(True)
        self.badge.setText("Reload failed" if self.load_error else "Unsaved changes" if self.draft.dirty else
                           "In use" if self.draft.doc["active"] else "Saved")
        self.footer.setText("Wait for the listener to finish before saving." if blocked else
                            "Each phrase can run an action immediately. A final phrase may arrive at stop."
                            if self.per_phrase else
                            "Saving changes this pipeline everywhere it is used. Scripts run on complete text.")

    def inspect(self, *_):
        key, draft = self.chart.key, self.draft
        if not self.editable or key is None:
            return
        self.controls()
        stage = isinstance(key, int)
        for button in (self.up, self.down, self.remove):
            button.setVisible(stage)
            button.setEnabled(stage)
        if stage:
            step = draft.steps[key]
            action = draft.action(step)
            self.up.setEnabled(key > int(bool(draft.luna)) and not action)
            self.down.setEnabled(step["type"] != "luna" and key < len(draft.steps)-1-int(draft.terminal))
            lane_title, description = title(step), detail(step)
            group = "Delivery   /   Final action" if action else f"Processing   /   Step {key+1}"
            if step["type"] == "luna":
                action_text = "Configure Luna"
                group = "Speech editing   /   First step"
            elif step["type"] in TOOLS:
                action_text = "Edit text" if TOOLS[step["type"]][2] else "Preview"
            elif step in nodes.scripts(draft.doc):
                action_text = "Edit Python"
                description = "Edit this script, test a draft or make a separate copy."
            elif step["type"] == "preset":
                action_text = "Open pipeline"
                description = "This step uses the saved pipeline. Editing it affects every reference."
            else:
                action_text = "Manage…"
                description = "This local executable is managed in the classic filter manager."
            if action:
                description += " Replaces the normal paste. No history copy is made."
        elif key == "capture":
            group, lane_title, description, action_text = "Source", "Microphone and gates", self.gates, "Configure"
        elif key == "recognition":
            group = "Recognition   /   Shared setting"
            lane_title = self.route.model if self.route else self.last_engine or "Offline"
            description = "Choose the provider, processing mode and exact model used for dictation."
            action_text = "Configure"
        elif key == "preview":
            group, lane_title = "While speaking", "Word preview"
            description = "Show words from compatible modes and control the privacy of the latest result."
            action_text = "Configure"
        else:
            group, lane_title = "Delivery   /   Shared setting", self.method
            description = "This method is shared by text pipelines. Choose it on the Pipeline page."
            action_text = "Delivery settings"
        self.kind.setText(group.upper())
        self.name_label.setText(single(lane_title, 70))
        self.description.setText(single(description, 170))
        self.edit.setText(action_text)
        self.edit.setVisible(bool(action_text))
        self.edit.setEnabled(bool(action_text))

    def open_step(self):
        if not self.editable or not self.edit.isEnabled():
            return
        key = self.chart.key
        if key in ("capture", "recognition"):
            self.shell.open(Recognize, "Mode" if key == "capture" else "Provider")
        elif key == "preview":
            from .extras import Overlay
            self.shell.open(Overlay)
        elif key == "delivery":
            while isinstance(self.shell.current, Timeline):
                current = self.shell.current
                self.shell.back()
                if self.shell.current is current:
                    return
            if self.shell.current is self.picker:
                self.picker.method.setFocus()
        elif isinstance(key, int):
            step = self.draft.steps[key]
            if step["type"] == "luna":
                self.configure_luna()
            elif step["type"] in TOOLS:
                draft = self.draft
                self.shell.open(Fields, step, lambda new: self.replace(draft, key, new))
            elif step in nodes.scripts(self.draft.doc):
                self.python(step)
            elif step["type"] == "preset":
                if self.draft.dirty:
                    self.shell.warn("Save this pipeline before opening a linked one.")
                    return
                self.shell.open(Timeline, step["name"], self.picker)
            else:
                if self.external():
                    self.picker.classic()

    def external(self):
        if not self.editable:
            return False
        if self.draft.dirty:
            self.shell.warn("Save or undo this draft before opening an external editor.")
            return False
        self.external_open = True
        return True

    def web(self):
        if self.external():
            self.picker.studio(False, self.name)

    def python(self, step=None):
        from .python_editor import PythonEditor
        if self.editable:
            self.shell.open(PythonEditor, self, step)

    def script_saved(self, draft, result, add):
        doc, stage = result["doc"], result["stage"]
        self.library_changed()
        if (self.draft is not draft or result["changed"] or doc["stages"] != draft.doc["stages"]):
            self.compare.show()
            self.shell.warn("Saved the script to the library. The pipeline changed elsewhere. "
                            "Compare or reload before adding the script from the gallery.")
            return
        draft.doc = doc
        self.load_error = ""
        self.compare.hide()
        if add:
            self.accept(draft, stage)
            self.shell.notify("Script saved · Save the pipeline to publish the new step.")
        else:
            self.redraw(self.chart.key)
            self.shell.notify("Saved script · " + stage["name"])

    def configure_luna(self):
        if not self.editable or self.draft.terminal:
            return
        draft = self.draft
        previous = draft.luna

        def apply(step):
            if not self.editable or self.draft is not draft or self.draft.luna != previous:
                self.shell.warn("The timeline changed. Open Luna settings again.")
            elif previous:
                self.replace(draft, 0, step)
            else:
                self.accept(draft, step)
        self.shell.open(Settings, previous or luna_defaults(), apply, adding=not previous)

    def add_filter(self):
        if self.editable:
            self.shell.open(Gallery, self)

    def add(self, step):
        if not self.editable:
            return
        draft = self.draft
        if step["type"] in TOOLS and TOOLS[step["type"]][2]:
            self.shell.open(Fields, step, lambda new: self.accept(draft, new))
        else:
            self.accept(draft, step)

    def accept(self, draft, step):
        if not self.editable or self.draft is not draft:
            return
        try:
            self.redraw(self.draft.add(step, self.chart.key))
        except ValueError as exc:
            self.shell.warn(str(exc))

    def replace(self, draft, key, step):
        if not self.editable or self.draft is not draft:
            return
        self.draft.replace(key, step)
        self.redraw(key)

    def move_by(self, amount):
        key = self.chart.key
        if isinstance(key, int) and self.editable:
            try:
                self.redraw(self.draft.move(key, amount))
            except ValueError as exc:
                self.shell.warn(str(exc))

    def drop(self):
        if self.editable and isinstance(self.chart.key, int):
            self.redraw(self.draft.remove(self.chart.key))

    def restore(self, redo=False):
        if self.editable:
            key = self.draft.undo(self.chart.key, redo=redo)
            self.redraw(key if key is not None else "recognition")
