"""Desktop settings. Visibility, editing consent and retention have separate controls."""
import os

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QCheckBox, QLineEdit

from .devices import BIN, SOUNDS, run_tool
from .theme import Button, Choice, GOLD, MINT, caption, label, line, note, panel
from .ui import Page
from ...core.engines import RECOGNITION
from ...core.paths import settings_folder
from ...core.process import detach
from ...core.signin import keys
from ...deliver.desktop import copy_clipboard


def marker(root, name, enabled):
    path = root / name
    if enabled:
        if not path.exists():
            path.touch(mode=0o600, exist_ok=False)
    else:
        path.unlink(missing_ok=True)


class Overlay(Page):
    title = "Words on screen"
    height_hint = 455
    hint = "Display changes take effect with the next recording."

    def __init__(self, shell):
        super().__init__(shell)
        self.body.addWidget(label("While you speak", 21, weight=500))
        group = panel(self.body)
        self.initial = self.words = QCheckBox("Show words during recognition")
        self.words.setChecked((self.home.root / "show-words").exists())
        group.addWidget(self.words)
        route = RECOGNITION.get(self.session.data.get("engine"))
        available = route and route.words_during_capture
        group.addWidget(note("This recognizer can show words as they arrive." if available else
                             "Choose Segmented or a Streaming model with word preview to see words before stopping."))
        group.addWidget(note("Hiding words leaves Luna’s Use edits active. An approved separate "
                             "Preview can still appear. Choose Luna in the timeline to review what it sends."))
        self.body.addLayout(line(None, Button("Save changes", self.apply, "primary")))

    def apply(self):
        try:
            marker(self.home.root, "show-words", self.words.isChecked())
        except OSError as exc:
            self.shell.warn(str(exc))
            return
        self.saved("Words on screen updated")


class Privacy(Page):
    title = "History and privacy"
    height_hint = 680
    hint = "Only new results are affected. Change storage between recordings."

    def __init__(self, shell):
        super().__init__(shell)
        from .results import HistoryPage, Unsent
        history = shell.back if isinstance(shell.current, HistoryPage) else lambda: shell.open(HistoryPage)
        self.body.addLayout(line(label("Dictation history", 21, weight=500), None,
                                 Button("View history", history)))
        group = panel(self.body)
        group.addWidget(caption("On this device"))
        self.initial = self.keep = QCheckBox("Save dictations")
        self.original = self.session.history.enabled()
        self.keep.setChecked(self.original)
        group.addWidget(self.keep)
        group.addWidget(note("Save up to 100 results and a separate copy of the latest original words. "
                             "Turning this off keeps existing files. You can clear saved results in History."))
        self.unsent = Button("Unsent results", lambda: shell.open(Unsent))
        group.addWidget(self.unsent)
        self.session.changed.connect(self.status)
        self.status(self.session.data)
        local = panel(self.body)
        local.addWidget(caption("Home page"))
        self.hide_preview = QCheckBox("Hide the last dictation on the home page")
        self.hide_preview.setChecked((self.home.root / "hide-last-preview").exists())
        local.addWidget(self.hide_preview)
        local.addWidget(note("The home page also hides the preview while saving is off."))
        audio = panel(self.body)
        audio.addWidget(caption("Audio"))
        audio.addWidget(note("Recording files and audio kept for retries are managed separately. "
                             "These text settings leave audio retention unchanged."))
        self.save = Button("Save changes", self.apply, "primary")
        self.body.addLayout(line(None, self.save))

    def status(self, data):
        count = len(data.get("unsent", ()))
        self.unsent.setText(f"Unsent results  ·  {count} in memory")
        self.unsent.setAccessibleName(self.unsent.text())
        self.unsent.setEnabled(bool(count))

    def apply(self):
        keep, hide = self.keep.isChecked(), self.hide_preview.isChecked()
        history, home, runtime = self.session.history, self.home, self.session.runtime
        original = self.original

        def update():
            if keep != original:
                history.configure(home, runtime, keep)
            try:
                marker(home.root, "hide-last-preview", hide)
            except OSError:
                if keep != original:
                    raise ValueError("Storage updated. Could not save the home page setting.") from None
                raise

        def failed(error):
            self.original = history.enabled()
            self.session.saved.emit()
            self.shell.warn(error)

        self.run(update, lambda _: self.saved("History and privacy updated"), failed=failed,
                 button=self.save, change="History and privacy")


LABELS = dict(assemblyai="AssemblyAI", soniox="Soniox", elevenlabs="ElevenLabs", openai="OpenAI",
              openrouter="OpenRouter", neoproxy="NeoProxy", anthropic="Anthropic", fish="Fish Audio")


class Keys(Page):
    title = "API keys"
    height_hint = 578
    hint = "Stored means a local key is readable. No provider is contacted."

    def __init__(self, shell):
        super().__init__(shell)
        self.body.addWidget(label("Direct API access", 21, weight=500))
        self.location = settings_folder().resolve()
        if self.home.root.resolve() != self.location:
            self.body.addWidget(note("This menu uses a custom settings folder. "
                                     "Open the regular GRUVE menu to manage its API keys.", GOLD))
            return
        group = panel(self.body)
        group.addWidget(caption("Provider"))
        self.initial = self.provider = Choice("API provider")
        self.provider.setEnabled(False)
        group.addWidget(self.provider)
        self.provider.currentIndexChanged.connect(self.select)
        self.status = note("Checking stored keys…")
        group.addWidget(self.status)
        self.entry = QLineEdit()
        self.entry.setEchoMode(QLineEdit.Password)
        self.entry.setAccessibleName("New API key")
        self.entry.setPlaceholderText("Paste a new key")
        self.entry.setInputMethodHints(Qt.ImhHiddenText | Qt.ImhSensitiveData | Qt.ImhNoPredictiveText)
        self.entry.setEnabled(False)
        group.addWidget(self.entry)
        self.save = Button("Save key", self.apply, "primary")
        self.save.setEnabled(False)
        self.entry.textChanged.connect(lambda value: self.save.setEnabled(bool(value)))
        self.entry.returnPressed.connect(self.save.click)
        group.addLayout(line(None, self.save))
        local = panel(self.body)
        local.addWidget(caption("Stored on this device"))
        local.addWidget(note(str(self.location / "keys"), MINT))
        local.addWidget(note("GRUVE keeps one private file per provider. Anyone running as your user "
                             "can read it. Subscription sign-ins are managed separately."))
        self.run(keys.availability, self.loaded)

    def loaded(self, states):
        self.states = states
        self.provider.fill([(f"{LABELS.get(key, key)}   ·   {status}", key)
                            for key, status in states.items()], self.provider.currentData() or "anthropic")
        self.provider.setEnabled(True)
        self.entry.setEnabled(True)
        self.select()

    def select(self):
        self.entry.clear()
        provider = self.provider.currentData()
        replacing = self.states[provider] != "not set"
        self.status.setText("Existing keys stay hidden. Replacing this key affects every pipeline "
                            "using it." if replacing else "No key is stored for this provider.")
        text = "Replace key" if replacing else "Save key"
        self.save.setText(text)
        self.save.setAccessibleName(text)

    def apply(self):
        provider = self.provider.currentData()
        if not self.entry.isEnabled() or not self.entry.text():
            return
        name = LABELS.get(provider, provider)
        if self.states[provider] != "not set" and not self.confirm(
                f"Replace the {name} key?", "Post-processors that use this provider will use the new key."):
            self.entry.clear()
            return
        value = self.entry.text()
        self.entry.clear()
        self.provider.setEnabled(False)
        self.entry.setEnabled(False)
        location = self.location

        def write():
            if settings_folder().resolve() != location:
                raise ValueError("Settings folder changed. Reopen API keys.")
            keys.set_key(provider, value)
            return keys.availability()

        def done(states):
            self.loaded(states)
            self.shell.notify(f"{name} key saved" if states[provider] == "stored"
                              else "Could not read the saved key")

        def failed(error):
            self.provider.setEnabled(True)
            self.entry.setEnabled(True)
            self.shell.warn(error)

        self.run(write, done, failed=failed, change="API key")

    def dispose(self):
        if hasattr(self, "entry"):
            self.entry.clear()
        super().dispose()


def sounds(args):
    result = run_tool("systemctl", "--user", *args, SOUNDS, timeout=20)
    if result.returncode and args[0] != "is-active":
        raise RuntimeError(result.stderr.strip() or "Could not change dictation sounds")
    return not result.returncode


class More(Page):
    title = "More controls"
    height_hint = 620
    hint = "You can also launch the classic picker with gruve menu --classic."

    def __init__(self, shell):
        super().__init__(shell)
        group = panel(self.body)
        group.addWidget(caption("GRUVE"))
        self.initial = Button("Open settings folder", lambda: self.launch(["xdg-open", str(self.home.root)]))
        group.addWidget(self.initial)
        group.addWidget(caption("Desktop"))
        self.sound = Button("Checking…", self.toggle_sounds)
        self.sound.setEnabled(False)
        group.addLayout(line(label("Dictation sounds"), None, self.sound))
        self.run(lambda: sounds(["is-active"]), self.update_sounds,
                 failed=lambda _: self.sound.setText("Unavailable"))
        if os.access(BIN / "gruve-canvas", os.X_OK):
            from ...service.native import canvas
            group.addWidget(Button("Open Voice Canvas", lambda: self.run(canvas,
                lambda _: self.shell.notify("Voice Canvas is ready"), change="Voice Canvas")))
        recovery = panel(self.body)
        recovery.addWidget(caption("Recovery"))
        last = self.session.history.path.with_name("last-transcript.txt")
        recovery.addWidget(note("The latest saved original can outlast a cleared history. "
                                "It may predate the last recording if saving is off."))
        copy = Button("Copy saved original", lambda: self.run(
            lambda: copy_clipboard(last.read_text()), lambda _: self.shell.notify("Copied saved original")))
        copy.setEnabled(last.is_file())
        recovery.addWidget(copy)

    def update_sounds(self, active):
        self.active = active
        self.sound.setText("Turn off" if active else "Turn on")
        self.sound.setEnabled(True)

    def toggle_sounds(self):
        args = ["disable" if self.active else "enable", "--now"]
        self.run(lambda: sounds(args), lambda _: self.update_sounds(not self.active),
                 button=self.sound, change="Dictation sounds")

    def launch(self, command):
        self.run(lambda: detach(command), lambda _: self.shell.notify("Opened on your desktop"))
