"""Edit per-provider, per-mode preferences without changing the active recording."""
from dataclasses import asdict, replace

from PySide6.QtCore import Qt
from PySide6.QtGui import QPainter
from PySide6.QtWidgets import QSlider, QSpinBox

from .theme import Button, Choice, GOLD, MINT, MUTED, box, caption, chevron, label, line, note, panel
from .ui import Page
from ...core.engines import AFTER_STOP, SEGMENTED, STREAMING, PROVIDERS, RECOGNITION
from ...core.gates import CaptureOptions
from ...core.segmentation import Segmentation
from ...service.selection import revision, settings_path

MODES = (AFTER_STOP, SEGMENTED, STREAMING)
EXPLAIN = {
    AFTER_STOP: "GRUVE records a file. Cloud recognition starts after you stop. On-device models can work during pauses.",
    SEGMENTED: "GRUVE listens for pauses and transcribes overlapping pieces as you talk. You control the cuts.",
    STREAMING: "The recognizer receives continuous audio as you speak. Its own endpoint detection controls the stream.",
    "Buffered phrases": "The local listener keeps phrases until you stop. It uses its own speech detector and saves no WAV.",
    "Each phrase": "The local listener delivers each phrase immediately. It uses its own speech detector and saves no WAV.",
}


class Scale(QSlider):
    def __init__(self, name, minimum, maximum):
        super().__init__(Qt.Horizontal)
        self.setAccessibleName(name)
        self.setRange(minimum, maximum)
        self.setMinimumHeight(23)
        self.setFocusPolicy(Qt.StrongFocus)

    def wheelEvent(self, event):
        event.ignore()


def slider(layout, name, low, high, unit="", *, off=None, factor=1):
    scale = Scale(name, low, high)
    field = label("", 14, MINT, 500)
    field.setAlignment(Qt.AlignRight | Qt.AlignVCenter)
    field.setMinimumWidth(80)
    title = label(name, 14)
    title.setFixedWidth(150)
    layout.addLayout(line(title, (scale, 1), field, gap=14))

    def changed(value):
        text = str(value) if factor == 1 else f"{value / factor:.2f}"
        field.setText(off if off and value == low else text + unit)

    scale.valueChanged.connect(changed)
    changed(scale.value())
    return scale


class Limit(QSpinBox):
    def __init__(self, name, minimum, maximum):
        super().__init__()
        self.setRange(minimum, maximum)
        self.setSuffix(" s")
        self.setSpecialValueText("Engine default")
        self.setAccessibleName(name)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setMinimumWidth(168)

    def wheelEvent(self, event):
        event.ignore()

    def optional(self):
        return None if self.value() == self.minimum() else self.value()

    def paintEvent(self, event):
        super().paintEvent(event)
        painter = QPainter(self)
        chevron(painter, self.width()-13, self.height()//4, -1)
        chevron(painter, self.width()-13, 3*self.height()//4)
        painter.end()


def preferences(route, root):
    if route.mode == SEGMENTED:
        return Segmentation.read(route.provider, root)
    return CaptureOptions.read(route.provider, route.mode, root)


class Recognize(Page):
    title = "Speech to text"
    hint = "Settings apply to the next recording. Only the displayed mode is saved."
    width_hint = 728
    height_hint = 984

    def __init__(self, shell, focus="Provider"):
        super().__init__(shell)
        self.drafts = {}
        self.original = {}
        self.revisions = {}
        self.errors = {}
        self.mode = self.key = None
        self.last = {}
        self.waiting = True
        self.focus = focus
        self.initial = self.provider = Choice("Provider")
        self.model = Choice("Model")
        self.use = Button("Use for dictation", self.apply, "primary")
        self.reset = Button("Reset defaults", self.defaults)
        self.summary = label("Loading providers…", 18, weight=500)
        self.summary.setMinimumWidth(1)
        self.body.addLayout(line((self.summary, 1), self.reset, self.use))
        header = panel(self.body, gap=9)
        header.addWidget(caption("Provider"))
        header.addLayout(line(Button("‹", lambda: self.cycle(-1), name="Previous provider"),
                              (self.provider, 1), Button("›", lambda: self.cycle(1), name="Next provider")))
        self.segments = {}
        self.tabs = box(gap=5)
        header.addWidget(caption("Mode"))
        for mode in MODES:
            tab = Button(mode, lambda m=mode: self.set_mode(m))
            tab.setCheckable(True)
            tab.setEnabled(False)
            self.tabs.addWidget(tab, 1)
            self.segments[mode] = tab
        header.addLayout(self.tabs)
        self.explain = note()
        header.addWidget(self.explain)
        header.addLayout(line(caption("Model"), (self.model, 1), gap=20))
        self.description = note()
        self.alert = note("", GOLD)
        header.addWidget(self.description)
        header.addWidget(self.alert)
        self.alert.hide()

        self.cuts = panel(self.body, gap=7)
        self.cuts.addWidget(caption("Segmented   /   choose a pause"))
        self.soft = slider(self.cuts, "Prefer a pause after", 1, 30, " s")
        self.hard = slider(self.cuts, "Always cut by", 5, 30, " s")
        self.pause = slider(self.cuts, "Pause detector", -81, -10, " dBFS", off="Earshot")
        self.soft.valueChanged.connect(lambda s: self.hard.setValue(max(s, self.hard.value())))
        self.hard.valueChanged.connect(lambda h: self.soft.setValue(min(h, self.soft.value())))
        self.cuts.addWidget(note("Move the last slider to use a level instead of Earshot. High levels can skip quiet words."))

        self.gates = panel(self.body, gap=7)
        self.detector = Choice("Voice activity detector")
        self.detector.fill([("Silero", "silero"), ("Earshot", "earshot"), ("Off", "off")])
        self.gates.addLayout(line(caption("Voice activity detection"), None, (self.detector, 1)))
        self.threshold = slider(self.gates, "Silero threshold", 1, 99, factor=100)
        self.floor = slider(self.gates, "Volume floor", -81, -10, " dBFS", off="Off")
        self.band = slider(self.gates, "Voice band", 0, 95, "%", off="Off")
        self.storage = note()
        self.gates.addWidget(self.storage)
        self.limits = panel(self.body, gap=8)
        self.limit = Limit("Recording limit in seconds", -1, 1209600)
        self.timeout = Limit("Recognition timeout in seconds", 0, 600)
        self.limits.addLayout(line(label("Recording limit", 14), (self.limit, 1),
                                   label("Timeout", 14), (self.timeout, 1), gap=12))
        self.limit_info = note()
        self.limits.addWidget(self.limit_info)
        self.provider.currentIndexChanged.connect(self.change_provider)
        self.model.currentIndexChanged.connect(self.describe)
        self.detector.currentIndexChanged.connect(self.describe)
        for value in (self.threshold, self.floor, self.band, self.pause):
            value.valueChanged.connect(self.describe)
        self.session.changed.connect(self.status)
        self.use.setEnabled(False)
        self.reset.setEnabled(False)
        self.provider.setEnabled(False)
        self.status(self.session.data)

    def cycle(self, step):
        if self.provider.count():
            self.provider.setCurrentIndex((self.provider.currentIndex() + step) % self.provider.count())

    def status(self, data):
        if self.waiting and data:
            self.waiting = False
            self.session.command({"command": "engines"}, self.populate, owner=self, failed=self.failed)
        elif self.waiting:
            self.summary.setText("Waiting for GRUVE")
        self.update_buttons()

    def failed(self, error):
        self.waiting = True
        self.shell.warn(error)

    def populate(self, catalog):
        self.names = catalog["engines"]
        active = catalog["engine"]
        route = RECOGNITION.get(active)
        providers = [(label, key) for key, label in PROVIDERS.items()
                     if any(name in self.names and r.provider == key for name, r in RECOGNITION.items())]
        if any(key not in RECOGNITION for key in self.names):
            providers.append(("Custom engines", "custom"))
        self.provider.fill(providers, route.provider if route else "custom")
        self.provider.setEnabled(True)
        self.mode = route.mode if route else None
        self.change_provider(active=active)
        if self.focus == "Model":
            self.initial = self.model
        elif self.focus == "Mode":
            self.initial = self.segments.get(self.mode, self.model)
        if self.shell.current is self:
            self.initial.setFocus()

    def change_provider(self, *_args, active=None):
        provider = self.provider.currentData()
        self.available = {
            key: RECOGNITION.get(key) for key in self.names
            if (RECOGNITION[key].provider if key in RECOGNITION else "custom") == provider
        }
        modes = [r.mode for r in self.available.values() if r]
        for name, tab in self.segments.items():
            tab.setEnabled(name in modes)
        selected = self.mode if self.mode in modes else next(iter(modes), None)
        self.set_mode(selected, active=active)

    def stash(self):
        if self.key:
            self.drafts[self.key] = self.settings()
            self.last[self.key] = self.model.currentData()

    def set_mode(self, mode, active=None):
        self.stash()
        old = RECOGNITION.get(self.model.currentData())
        self.mode = mode
        self.key = (self.provider.currentData(), mode) if mode in MODES else None
        for name, tab in self.segments.items():
            tab.setChecked(name == mode)
        rows = []
        matching = None
        for name, item in self.available.items():
            if item is None or item.mode not in MODES:
                rows.append((f"{item.label}  ·  {item.mode}" if item else name, name))
            elif item.mode == mode:
                if old and old.model == item.model:
                    matching = name
                rows.append((item.model + ("   ·   Legacy" if item.legacy else ""), name))
        self.model.fill(rows, active or self.last.get(self.key) or matching)
        route = RECOGNITION.get(self.model.currentData())
        self.limits.parentWidget().setVisible(bool(self.key))
        self.cuts.parentWidget().setVisible(mode == SEGMENTED)
        self.gates.parentWidget().setVisible(mode in (AFTER_STOP, SEGMENTED))
        if self.key:
            if self.key not in self.original:
                path = settings_path(self.model.currentData(), self.home.root)
                self.revisions[self.key] = revision(path)
                try:
                    selected = preferences(route, self.home.root)
                except (OSError, ValueError) as exc:
                    self.errors[self.key] = str(exc)
                    selected = None
                self.original[self.key] = selected
            self.display(self.drafts.get(self.key) or self.original[self.key] or self.default_values())
        self.describe()

    def default_values(self):
        return Segmentation() if self.mode == SEGMENTED else CaptureOptions.defaults(self.mode)

    def defaults(self):
        self.errors.pop(self.key, None)
        self.display(self.default_values())
        self.describe()
        self.shell.notify("Defaults loaded for this mode. Choose Use for dictation to save.")

    def display(self, settings):
        if isinstance(settings, Segmentation):
            self.hard.setValue(settings.hard)
            self.soft.setValue(settings.soft)
            self.pause.setValue(settings.pause_db or -81)
            settings = settings.options
        self.detector.setCurrentIndex(self.detector.findData(settings.detector))
        self.threshold.setValue(settings.threshold)
        self.floor.setValue(settings.floor_db or -81)
        self.band.setValue(settings.band_percent)
        self.limit.setValue(-1 if settings.max_seconds is None else settings.max_seconds)
        self.timeout.setValue(settings.timeout or 0)

    def settings(self):
        value = CaptureOptions(
            detector=self.detector.currentData(), threshold=self.threshold.value(),
            floor_db=self.floor.value() if self.floor.value() > -81 else None,
            band_percent=self.band.value(), max_seconds=self.limit.optional(), timeout=self.timeout.optional())
        if self.mode == SEGMENTED:
            return Segmentation(self.soft.value(), self.hard.value(), value.enabled, value,
                                self.pause.value() if self.pause.value() > -81 else None)
        return value

    def describe(self, *_):
        name = self.model.currentData()
        route = RECOGNITION.get(name)
        if not name:
            return
        mode = route.mode if route else ""
        self.summary.setText(self.provider.currentText() + ("   ·   " + mode if self.key else ""))
        self.explain.setText(EXPLAIN.get(mode, "Configured by your custom engine command."))
        self.threshold.setEnabled(self.detector.currentData() == "silero")
        hints = []
        if route:
            if route.words_during_capture:
                hints.append("Word preview available while recording.")
            elif mode == STREAMING:
                hints.append("Streams audio. Words arrive after you stop.")
            elif mode == AFTER_STOP:
                hints.append("Text arrives after you stop.")
            else:
                hints.append("The listener uses separate audio controls.")
        self.description.setText(" ".join(hints))
        self.description.setVisible(bool(hints))
        if self.key:
            level = self.floor.value() > -81 or self.band.value() > 0
            custom = level or self.detector.currentData() == "earshot" or (
                self.detector.currentData() == "silero" and self.threshold.value() != 15)
            keep = mode == AFTER_STOP or custom or self.detector.currentData() == "off"
            archive = ("Keeps the original WAV locally, including filtered sound." if keep else
                       "Default Silero trims long silences from the saved WAV.")
            self.storage.setText("Voice band measures energy at 90–4100 Hz. It can’t identify a speaker. " + archive)
            timeout = 540 if self.key == ("local", SEGMENTED) else 120
            info = f"Built-in defaults are unlimited recording and a {timeout} s timeout. A limit of 0 s is unlimited."
            if mode == STREAMING:
                info += " Audio gates are unavailable because Streaming needs the full audio clock."
            self.limit_info.setText(info)
        message = self.errors.get(self.key, "")
        if message:
            message += " Use Reset defaults to repair it."
        elif route and route.legacy:
            message = f"Legacy model · scheduled retirement {route.retires}. Availability depends on the provider."
        if name in self.shell.overrides:
            message += " A custom launcher overrides this engine and may ignore its settings."
        self.alert.setText(message.strip())
        self.alert.setVisible(bool(message))
        self.height_hint = {SEGMENTED: 964, AFTER_STOP: 817, STREAMING: 645}.get(mode, 510)
        if message:
            self.height_hint += 35
        if self.shell.current is self:
            self.shell.fit(self)
        self.update_buttons()

    def update_buttons(self):
        data = self.session.data
        ready = data.get("state") in ("idle", "error") or data.get("queue_select")
        self.use.setEnabled(bool(ready and self.model.currentData() and self.key not in self.errors
                                 and self.provider.isEnabled()))
        self.reset.setEnabled(bool(self.key and self.provider.isEnabled()))
        self.use.setToolTip("" if ready else "Wait for the microphone to be free.")

    def apply(self):
        name = self.model.currentData()
        command = {"command": "engine", "name": name}
        if self.key:
            settings = self.settings()
            original = self.original[self.key]
            if isinstance(original, Segmentation) and original.capture is None:
                original = replace(original, capture=original.options)
            if settings != original:
                command.update(command="configure", root=str(self.home.root.resolve()),
                               settings=asdict(settings), revision=self.revisions[self.key])
        self.inner.setEnabled(False)
        self.shell.notify("Applying settings…", MUTED)

        def finish():
            self.inner.setEnabled(True)
            self.update_buttons()

        self.session.command(command, lambda _: self.saved("Dictation settings applied"),
                             owner=self, finally_=finish, change="Dictation settings")
