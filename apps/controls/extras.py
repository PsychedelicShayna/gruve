"""Controls outside the processing chain."""
import os

from PySide6.QtWidgets import QCheckBox

from .devices import BIN, SOUNDS, run_tool
from .pipelines import COMMAND
from .theme import Button, caption, label, line, note, panel
from .ui import Page
from ...core.engines import RECOGNITION
from ...core.process import detach
from ...deliver.desktop import copy_clipboard


class Overlay(Page):
    title = "Overlay and privacy"
    height_hint = 535
    hint = "Overlay changes apply to your next recording."

    def __init__(self, shell):
        super().__init__(shell)
        self.body.addWidget(label("While you speak", 21, weight=500))
        group = panel(self.body)
        self.initial = self.words = QCheckBox("Show words during recognition")
        self.words.setChecked((self.home.root / "show-words").exists())
        group.addWidget(self.words)
        route = RECOGNITION.get(self.session.data.get("engine"))
        available = route and route.words_during_capture
        group.addWidget(note("The selected model can show words as they arrive." if available else
                            "Choose Segmented or a Streaming model with word preview to see text before stopping."))
        group.addWidget(note("Turning this off skips Luna Preview. Luna Apply can still send text to OpenAI and edit it."))
        local = panel(self.body)
        self.hide_preview = QCheckBox("Hide the last dictation on the home page")
        self.hide_preview.setChecked((self.home.root / "hide-last-preview").exists())
        local.addWidget(self.hide_preview)
        local.addWidget(note("This hides the preview. Results are still saved to local history."))
        self.body.addLayout(line(None, Button("Save changes", self.apply, "primary")))

    def apply(self):
        try:
            for name, box in (("show-words", self.words), ("hide-last-preview", self.hide_preview)):
                path = self.home.root / name
                if box.isChecked():
                    if not path.exists():
                        path.touch(mode=0o600, exist_ok=False)
                else:
                    path.unlink(missing_ok=True)
        except OSError as exc:
            self.shell.warn(str(exc))
            return
        self.saved("Display settings saved")


def sounds(args):
    result = run_tool("systemctl", "--user", *args, SOUNDS, timeout=20)
    if result.returncode and args[0] != "is-active":
        raise RuntimeError(result.stderr.strip() or "Could not change dictation sounds")
    return not result.returncode


class More(Page):
    title = "More controls"
    height_hint = 660
    hint = "The classic picker remains available with gruve menu --classic."

    def __init__(self, shell):
        super().__init__(shell)
        group = panel(self.body)
        group.addWidget(caption("Desktop"))
        self.sound = Button("Checking…", self.toggle_sounds)
        self.sound.setEnabled(False)
        group.addLayout(line(label("Dictation sounds"), None, self.sound))
        self.run(lambda: sounds(["is-active"]), self.update_sounds,
                 failed=lambda _: self.sound.setText("Unavailable"))
        if os.access(BIN / "gruve-canvas", os.X_OK):
            group.addWidget(Button("Open canvas", lambda: self.launch([str(BIN / "gruve-canvas")])))
        group.addWidget(Button("Open settings folder", lambda: self.launch(["xdg-open", str(self.home.root)])))
        config = [COMMAND, "--config", str(self.session.config), "--runtime",
                  str(self.session.runtime), "--state", str(self.session.state)]
        group.addWidget(Button("Classic picker", lambda: self.launch([*config, "menu", "--classic"])))
        recovery = panel(self.body)
        recovery.addWidget(caption("Recovery"))
        recovery.addWidget(note("The last raw transcript is saved separately, even if history has been cleared."))
        last = self.session.history.path.with_name("last-transcript.txt")
        copy = Button("Copy last raw transcript", lambda: self.run(
            lambda: copy_clipboard(last.read_text()), lambda _: self.shell.notify("Copied original words")))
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
        self.run(lambda: detach(command), lambda _: self.shell.close())
