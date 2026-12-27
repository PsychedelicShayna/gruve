"""Quick settings and the most recent saved dictation."""
from html import escape

from PySide6.QtCore import Qt, QEvent
from PySide6.QtWidgets import QLineEdit, QWidget

from .art import Glyph, Wave
from .devices import Assistant, Phone, assistant_name, assistant_state, phone_status
from .extras import More, Overlay
from .pipelines import Pipelines, pipeline_name
from .recognize import Recognize
from .results import HistoryPage, QueuePage, changes, duration, single
from .theme import Button, GOLD, MINT, MUTED, box, caption, label, line, note, panel, rule
from .ui import Page
from .voices import Voices, current_voice
from ...core.engines import PROVIDERS, RECOGNITION
from ...hear.envelope import checked


class Row(Button):
    def __init__(self, glyph, name, open_page, terms, color="#d7e1ee"):
        super().__init__("", open_page, "row", name=name)
        self.name = name
        self.terms = (name + " " + terms).casefold()
        self.setFixedHeight(39)
        content = box(self, gap=11, margin=(4, 0, 9, 0))
        content.addWidget(Glyph(glyph))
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
        self.body.addWidget(self.heading)
        self.rows = {}
        self.links = box(vertical=True, gap=1)
        self.body.addLayout(self.links)
        self.current_id = None
        self.aux_busy = False
        self.more = Button("Edit   ›", self.edit, name="Edit pipeline")
        self.nav(11, "Pipeline", Pipelines, "edit filters studio gallery python script cleanup action delivery paste",
                 MINT, extra=self.more)
        for name, glyph, hints in (
            ("Provider", 0, "speech dictation " + " ".join(PROVIDERS.values())),
            ("Mode", 7, "segmented streaming after stop pause recording timing microphone detector volume VAD"),
            ("Model", 3, " ".join(r.model for r in RECOGNITION.values())),
        ):
            self.nav(glyph, name, Recognize, hints, args=(name,))
        self.nav(2, "Overlay", Overlay, "preview hide words display privacy")
        self.nav(3, "Read aloud", Voices, "tts voice speed kokoro phonon")
        self.nav(5, "Number One", Assistant, "wake word control codex trial talk")
        self.nav(6, "Phone", Phone, "pair microphone")
        self.divider = rule()
        self.links.addSpacing(5)
        self.links.addWidget(self.divider)
        self.links.addSpacing(5)
        self.nav(8, "Queue", QueuePage, "hold pause pending paste")
        self.nav(9, "History", HistoryPage, "save copy original edit results")
        self.nav(10, "More", More, "sounds canvas classic settings folder raw recover")
        self.rows["More"].update_value("Desktop")
        self.empty = note("No matching controls.")
        self.links.addWidget(self.empty)
        self.search.textChanged.connect(self.filter)
        self.search.returnPressed.connect(self.open_first)
        self.session.changed.connect(self.status)
        self.session.saved.connect(self.settings)
        self.session.results.connect(self.latest)
        self.status(self.session.data)
        self.settings()

    def nav(self, glyph, name, page, terms, color="#d7e1ee", *, args=(), extra=None):
        row = Row(glyph, name, lambda: self.shell.open(page, *args), terms, color)
        self.rows[name] = row
        if extra:
            self.links.addLayout(line((row, 1), extra))
        else:
            self.links.addWidget(row)

    def edit(self):
        self.shell.open(Pipelines)
        if isinstance(self.shell.current, Pipelines) and self.home.preset():
            self.shell.current.editor()

    def settings(self):
        name = self.home.preset()
        self.rows["Pipeline"].update_value(pipeline_name(name))
        self.rows["Overlay"].update_value("Show words" if (self.home.root / "show-words").exists() else "Off")
        self.latest(self.session.entries)

    def status(self, data):
        key = data.get("engine")
        route = RECOGNITION.get(key)
        provider = PROVIDERS[route.provider] if route else "Custom" if key else "Offline"
        self.rows["Provider"].update_value(provider)
        self.rows["Mode"].update_value(route.mode if route else "—")
        self.rows["Model"].update_value(route.model if route else key or "—")
        jobs = data.get("queue", [])
        value = "Offline" if not data else "Empty"
        if jobs:
            value = f"{len(jobs)}   ·   {jobs[0]['state'].capitalize()}"
        self.rows["Queue"].update_value(value)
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
        self.rows["History"].update_value(f"{len(rows)} saved")
        item = rows[0] if rows else None
        if not item or (self.home.root / "hide-last-preview").exists():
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
        target_height = 848 if self.current_id else 674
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
        self.more.setVisible(not self.rows["Pipeline"].isHidden())
        self.empty.setVisible(not self.matches())

    def matches(self):
        return [row for row in self.rows.values() if not row.isHidden()]

    def open_first(self):
        if matches := self.matches():
            matches[0].click()

    def eventFilter(self, obj, event):
        if event.type() == QEvent.KeyPress and obj is getattr(self, "search", None):
            if event.key() in (Qt.Key_Down, Qt.Key_Up) and (matches := self.matches()):
                matches[0 if event.key() == Qt.Key_Down else -1].setFocus()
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
            for name, get in (("Phone", phone_status), ("Number One", lambda: assistant_name(assistant_state())),
                              ("Read aloud", current_voice)):
                self.run(get, self.rows[name].update_value, finally_=finished)
