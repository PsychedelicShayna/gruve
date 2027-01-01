"""Quick settings, the pipelines in use and the most recent saved dictation."""
from html import escape

from PySide6.QtCore import Qt, QEvent
from PySide6.QtWidgets import QLineEdit, QWidget

from .art import Wave
from .devices import Assistant, Phone, assistant_name, assistant_state, phone_status
from .launcher_parts import Icon, Watch, later
from .launcher_status import heading, pipeline_name, recording
from .recognize import Recognize
from .results import HistoryPage, QueuePage, changes, duration, single
from .theme import Button, Elided, GOLD, MINT, MUTED, SKY, box, caption, label, line, note, panel, rule
from .ui import Page
from .voices import Voices, current_voice
from ...core.engines import PROVIDERS, RECOGNITION
from ...hear.envelope import checked


Pipelines, Studio = later("pipelines", "Pipelines"), later("graph_studio", "Studio")


class Row(Button):
    def __init__(self, glyph, name, open_page, terms, color="#d7e1ee"):
        super().__init__("", open_page, "row", name=name)
        self.name = name
        self.terms = (name + " " + terms).casefold()
        self.setFixedHeight(37)
        content = box(self, gap=11, margin=(4, 0, 9, 0))
        content.addWidget(Icon(glyph))
        content.addWidget(label(name, 16))
        content.addStretch()
        self.value = label("…", 15, color, 500)
        self.value.setMinimumWidth(1)
        content.addWidget(self.value)
        content.addWidget(label("›", 21, MUTED))
        for widget in self.findChildren(QWidget):
            widget.setAttribute(Qt.WA_TransparentForMouseEvents)

    def update_value(self, text):
        self.full = str(text)
        self.value.setText(self.value.fontMetrics().elidedText(self.full, Qt.ElideRight, 252))
        self.setToolTip(self.full)
        self.setAccessibleName(self.name + "   " + self.full)


class Menu(Page):
    width_hint = 591
    height_hint = 875
    hint = "↑ ↓   Navigate       ↵   Open       Ctrl K   Search       Esc   Close"

    def __init__(self, shell):
        super().__init__(shell)
        self.initial = self.search = QLineEdit()
        self.search.setAccessibleName("Search voice controls")
        self.search.setPlaceholderText("Search controls or start typing…")
        self.search.setClearButtonEnabled(True)
        self.search.installEventFilter(self)
        self.body.addWidget(self.search)
        self.clip = panel(self.body, margin=(16, 13, 16, 13), gap=6)
        self.when = label("", 13, MUTED)
        self.clip.addLayout(line(caption("Last dictation"), None, self.when))
        self.wave = Wave(28)
        self.clip.addWidget(self.wave)
        self.preview = label("", 16, wrap=True)
        self.preview.setTextFormat(Qt.RichText)
        self.clip.addWidget(self.preview)
        self.summary = note("", GOLD)
        self.copy_button = Button("Copy", self.copy_last)
        self.clip.addLayout(line((self.summary, 1), Button("Review", self.review, "link"), self.copy_button))
        self.heading = caption("Quick settings")
        self.now, self.next = Elided("", 13, SKY, 500), Elided("", 13, MINT, 500)
        self.body.addLayout(line(self.heading, None, self.now, self.next, gap=16))
        self.rows = {}
        self.links = box(vertical=True, gap=1)
        self.body.addLayout(self.links)
        self.current_id = None
        self.aux_busy = False
        self.more = Button("Edit   ›", self.edit, name="Edit post-processor")
        self.nav(11, "Post-processor", Pipelines, "pipeline switch apply processing off cleanup action delivery paste raw words",
                 MINT, extra=self.more)
        self.nav("studio", "Studio", Studio, "edit create new pipelines scripts python prompts filters steps "
                 "graph nodes wires timeline gallery library rename duplicate files reference")
        for name, glyph, hints in (
            ("Provider", 0, "speech dictation " + " ".join(PROVIDERS.values())),
            ("Mode", 7, "segmented streaming after stop pause recording timing microphone detector volume VAD"),
            ("Model", 3, " ".join(r.model for r in RECOGNITION.values())),
        ):
            self.nav(glyph, name, Recognize, hints, args=(name,))
        self.nav(2, "Words on screen", later("extras", "Overlay"), "overlay preview show hide live words display")
        self.nav(3, "Read aloud", Voices, "tts voice speed kokoro phonon")
        self.nav(5, "Number One", Assistant, "wake word control codex trial talk converse scout GPT Live Epsilon Zero Miko call microphone mute live buffer preview handoff debug")
        self.nav(6, "Phone", Phone, "pair microphone")
        self.divider = rule()
        self.links.addSpacing(4)
        self.links.addWidget(self.divider)
        self.links.addSpacing(4)
        self.nav(8, "Queue", QueuePage, "hold pause pending paste unsent not delivered recover")
        self.nav(9, "History", HistoryPage, "save copy original edit results")
        self.nav("privacy", "Privacy", later("extras", "Privacy"), "history saving retention hide last dictation stop storing")
        self.nav("key", "API keys", later("extras", "Keys"), "key token provider openai anthropic soniox assemblyai sign in")
        self.nav(10, "More", later("extras", "More"), "sounds voice canvas whiteboard classic settings folder raw recover")
        self.rows["API keys"].update_value("Add or replace")
        self.rows["More"].update_value("Desktop")
        # Typing a pipeline's name opens it for review. Enter there applies it.
        self.found = []
        self.results = box(vertical=True, gap=1)
        self.links.addLayout(self.results)
        self.empty = note("No matching controls.")
        self.links.addWidget(self.empty)
        self.search.textChanged.connect(self.filter)
        self.search.returnPressed.connect(self.open_first)
        self.session.changed.connect(self.status)
        self.session.saved.connect(self.settings)
        self.session.results.connect(self.latest)
        self.names = []
        self.watch = Watch(self, self.settings)
        self.settings()
        self.status(self.session.data)

    def nav(self, glyph, name, page, terms, color="#d7e1ee", *, args=(), extra=None):
        row = Row(glyph, name, lambda: self.shell.open(page, *args), terms, color)
        self.rows[name] = row
        if extra:
            self.links.addLayout(line((row, 1), extra))
        else:
            self.links.addWidget(row)

    def edit(self):
        self.shell.open(Studio, self.home.preset())

    def settings(self):
        self.rows["Words on screen"].update_value("On" if (self.home.root / "show-words").exists() else "Off")
        self.names = self.home.processor_names()
        self.rows["Studio"].update_value("Graphs, files and tests")
        self.pipelines(self.session.data)
        self.latest(self.session.entries)

    def pipelines(self, data):
        """Name the recording in front and the next one separately. They can differ after a switch."""
        take, name = recording(data), pipeline_name(self.home.preset())
        self.rows["Post-processor"].update_value(name)
        self.now.setVisible(bool(take))
        # Two long names do not fit beside each other, and the row below names the next one already.
        current = pipeline_name(take.get("preset")) if take else None
        self.next.setVisible(current != name)
        if take:
            self.now.setText(f"{heading(take)}: {current}")
        self.next.setText(f"Next{'' if take else ' recording'}: {name}")

    def status(self, data):
        key = data.get("engine")
        route = RECOGNITION.get(key)
        provider = PROVIDERS[route.provider] if route else "Custom" if key else "Offline"
        self.rows["Provider"].update_value(provider)
        self.rows["Mode"].update_value(route.mode if route else "—")
        self.rows["Model"].update_value(route.model if route else key or "—")
        jobs, unsent = data.get("queue") or [], len(data.get("unsent") or ())
        value = "Offline" if not data else "Empty"
        if jobs:
            value = f"{len(jobs)}   ·   {jobs[0]['state'].capitalize()}"
        self.rows["Queue"].update_value(value + (f"   ·   {unsent} not delivered" if unsent else ""))
        self.pipelines(data)
        if data.get("error") and data["error"] != getattr(self, "last_warning", None):
            self.shell.warn(data["error"])
        self.last_warning = data.get("error")
        self.filter()

    def copy_last(self):
        if self.current_id:
            self.copy(self.current_id)

    def review(self):
        self.shell.open(HistoryPage, self.current_id)

    def latest(self, rows):
        saving = self.session.history.enabled()
        self.rows["History"].update_value(f"{len(rows)} saved")
        self.rows["Privacy"].update_value("Saving dictations" if saving else "Not saving dictations")
        item = rows[0] if rows else None
        # An older result must not reappear here once saving is off.
        if not item or not saving or (self.home.root / "hide-last-preview").exists():
            self.current_id = None
            self.preview.clear()
            self.summary.clear()
            self.when.clear()
            self.wave.show_peaks([])
        else:
            self.current_id = item["id"]
            clip = checked(item.get("clip"))
            self.wave.show_peaks(clip["peaks"] if clip else [])
            self.when.setText("    /    ".join(filter(None, (single(pipeline_name(item["preset"]), 30),
                                                                 duration(clip)))))
            result, original = single(item["text"], 86), single(item["raw"], 86)
            rich, count = changes(original, result)
            self.preview.setText(rich if count and count < 4 else escape(result))
            changed = item["text"] != item["raw"]
            self.summary.setText(item["status"] + ("   ·   Edited" if changed else ""))
        target_height = 946 if self.current_id else 772
        resized = self.height_hint != target_height
        self.height_hint = target_height
        if resized and self.shell.current is self:
            self.shell.fit(self)
        self.filter()

    def filter(self, *_):
        query = self.search.text().casefold().split()
        self.clip.parentWidget().setVisible(bool(self.current_id) and not query)
        self.divider.setVisible(not query)
        self.heading.setText("RESULTS" if query else "QUICK SETTINGS")
        for row in self.rows.values():
            terms = row.terms + " " + row.value.text().casefold()
            row.setVisible(all(word in terms for word in query))
        self.more.setVisible(not self.rows["Post-processor"].isHidden())
        self.find_pipelines(query)
        self.empty.setVisible(not self.matches())

    def find_pipelines(self, query):
        names = [n for n in self.names if query and all(word in n.casefold() for word in query)][:6]
        if names != [row.name for row in self.found]:
            for row in self.found:
                self.results.removeWidget(row)
                row.hide()
                row.deleteLater()
            self.found = [Row(11, name, lambda n=name: self.shell.open(Pipelines, n), "", MINT) for name in names]
            for row in self.found:
                self.results.addWidget(row)
                row.show()  # Qt shows new children later. Enter must find them now.
        for row in self.found:
            row.update_value("In use" if row.name == self.home.preset() else "Review and apply")

    def matches(self):
        return [row for row in (*self.rows.values(), *self.found) if not row.isHidden()]

    def find(self):
        self.search.setFocus()
        self.search.selectAll()

    def open_first(self):
        if matches := self.matches():
            matches[0].click()

    def eventFilter(self, obj, event):
        if event.type() == QEvent.KeyPress and obj is getattr(self, "search", None):
            if event.key() in (Qt.Key_Down, Qt.Key_Up) and (matches := self.matches()):
                matches[0 if event.key() == Qt.Key_Down else -1].setFocus()
                return True
            if event.key() == Qt.Key_Escape and self.search.text():
                self.search.clear()
                return True
        return super().eventFilter(obj, event)

    def shown(self):
        super().shown()
        self.search.selectAll()
        self.settings()
        self.session.read_history()
        if not self.aux_busy:
            self.aux_busy = 3
            def finished():
                self.aux_busy -= 1
            def voice_summary():
                states = assistant_state()
                call = states.get("live")
                if call:
                    phase = call.get("phase", "")
                    return "GPT Live · " + (call["wake"] if phase == "ready" else phase.title())
                return assistant_name(states)
            for name, get in (("Phone", phone_status), ("Number One", voice_summary),
                              ("Read aloud", current_voice)):
                self.run(get, self.rows[name].update_value, finally_=finished)
