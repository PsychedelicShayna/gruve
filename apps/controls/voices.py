"""Configure the existing GRUVE speech dispatcher without playing a sample."""
from .theme import Button, Choice, MINT, caption, label, line, note, panel
from .ui import Page
from .recognize import slider
from ...core.control import request
from ...core.paths import SPEECH, runtime_folder


def short_name(choice):
    place, _, name = choice.partition(":")
    if place == "xai":
        return f"{name.title()} · xAI"
    if name == "phonon-31m":
        return "Phonon 31M"
    prefix, _, voice = name.partition("_")
    accent = {"b": "British", "a": "American"}.get(prefix[:1], "Kokoro")
    return f"{voice.title()} · {accent}" if voice else choice


def current_voice():
    try:
        data = request(runtime_folder(SPEECH), {"command": "indicator"}, connect=1, reply=2)
        return short_name(data["choice"])
    except (OSError, ValueError, KeyError, RuntimeError):
        return "Offline"


def choices():
    from ...speak.dispatch.__main__ import roster
    status = request(runtime_folder(SPEECH), {"command": "status"}, connect=2, reply=75)
    return status, roster(offline=True, preferred=status["choice"])


class Voices(Page):
    title = "Read aloud"
    height_hint = 575
    hint = "Choosing a voice stops current playback. Loading a local voice can take a minute."

    def __init__(self, shell):
        super().__init__(shell)
        self.voices = {}
        self.summary = label("Reading the voice catalog…", 19, weight=500)
        self.body.addWidget(self.summary)
        self.initial = self.picker = Choice("Reading voice")
        self.body.addWidget(self.picker)
        self.about = note()
        self.body.addWidget(self.about)
        self.options = panel(self.body)
        self.options.addWidget(caption("Local voice"))
        self.speed = slider(self.options, "Speed", 50, 200, " ×", factor=100)
        self.silence = slider(self.options, "Initial silence", 0, 100, " tokens")
        self.options.addWidget(Button("Reset this voice", lambda: self.describe(defaults=True)))
        self.options.parentWidget().hide()
        self.save = Button("Use this voice", self.apply, "primary")
        self.picker.setEnabled(False)
        self.save.setEnabled(False)
        self.body.addLayout(line(None, self.save))
        self.picker.currentIndexChanged.connect(self.describe)
        self.run(choices, self.loaded, failed=self.unavailable)

    def unavailable(self, error):
        self.summary.setText("Read aloud is unavailable")
        self.about.setText("Start the speech dispatcher and reopen this page.")
        self.summary.setToolTip(error)

    def loaded(self, response):
        status, rows = response
        self.tweaks = status.get("tweaks", {})
        self.voices = {entry["id"]: entry for entry in rows}
        self.picker.fill([(entry["name"], entry["id"]) for entry in rows], status["choice"])
        self.picker.setEnabled(bool(rows))
        self.save.setEnabled(bool(rows))
        self.describe()
        self.picker.setFocus()

    def describe(self, *_args, defaults=False):
        key = self.picker.currentData()
        if not key:
            self.summary.setText("No available voices")
            return
        voice = self.voices[key]
        self.summary.setText(short_name(key))
        local = key.startswith("local:")
        self.options.parentWidget().setVisible(local)
        if local:
            self.about.setText(f"{voice['style']}   ·   {voice['language_name']}   ·   On device")
            params = dict(voice["defaults"])
            if not defaults:
                params.update(self.tweaks.get(key, {}))
            self.speed.setValue(round(params["speed"] * 100))
            self.silence.setValue(params["initial_silence"])
        else:
            self.about.setText("xAI synthesizes selected text in the cloud.")

    def apply(self):
        key = self.picker.currentData()
        data = {"command": "choose", "choice": key}
        if key.startswith("local:"):
            data.update(tweaks=dict(speed=self.speed.value()/100, initial_silence=self.silence.value()))
        self.shell.notify("Loading voice…", MINT, 75000)
        self.inner.setEnabled(False)
        self.run(lambda: request(runtime_folder(SPEECH), data, connect=2, reply=75),
                 lambda _: self.saved("Selected " + short_name(key)),
                 finally_=lambda: self.inner.setEnabled(True), change="Voice selection")
