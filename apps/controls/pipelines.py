"""Quick selection and explicit entry points for editing the processing chain."""
from pathlib import Path

from PySide6.QtWidgets import QInputDialog

from .theme import Button, Choice, caption, label, line, note, panel
from .ui import Page
from ...core.process import detach
from ...shape.filters import chain, library
from ...shape.filters.presets import preset_stages
from ...shape.filters.stages import Luna

COMMAND = str(Path(__file__).resolve().parents[2] / "service/bin/gruve")


def delivery_name(method):
    return {"ctrl-shift-v": "Ctrl + Shift + V", "ctrl-v": "Ctrl + V", "type": "Type the text"}.get(method, method)


def pipeline_name(name):
    return name or "Raw words"


def listener_busy(data):
    # A process engine can choose the pipeline for each phrase right up to delivery.
    return bool(data and not data.get("queue") and
                (data.get("state") not in ("idle", "error") or data.get("pipeline", "idle") not in ("idle", "error")))


class Pipelines(Page):
    title = "Pipeline"
    height_hint = 642
    hint = "Queued recordings keep their steps. Phrase listeners select steps at delivery."

    def __init__(self, shell):
        super().__init__(shell)
        self.body.addWidget(label("Speech processing", 21, weight=500))
        self.body.addWidget(note("Choose how GRUVE handles recognized text. A final action takes over delivery."))
        group = panel(self.body)
        group.addLayout(line(caption("Pipeline"), None, Button("+  New pipeline", self.new)))
        self.initial = self.picker = Choice("Pipeline")
        group.addWidget(self.picker)
        self.detail = note()
        group.addWidget(self.detail)
        self.edit = Button("Edit timeline", self.editor)
        self.script = Button("Python gallery", lambda: self.editor(python=True))
        group.addLayout(line(self.edit, self.script, None, Button("Manage…", self.classic, "link")))
        delivery = panel(self.body)
        delivery.addWidget(caption("Delivery"))
        self.method = Choice("Delivery method")
        self.delivery = note()
        delivery.addWidget(self.method)
        delivery.addWidget(self.delivery)
        self.use = Button("Use pipeline", self.activate, "primary")
        self.reason = note("")
        self.body.addLayout(line((self.reason, 1), self.use))
        self.method.fill([(delivery_name(n), n) for n in self.home.input_names()], self.home.input_method())
        self.picker.currentIndexChanged.connect(self.describe)
        self.session.changed.connect(self.status)
        self.load(self.home.preset())

    def load(self, selection):
        names = self.home.preset_names()
        self.unavailable = selection if selection and selection not in names else None
        choices = [("Raw words", None), *((n, n) for n in names)]
        if self.unavailable:
            choices.insert(0, (f"{selection}  ·  Outside the library", selection))
        self.picker.fill(choices, selection)
        self.describe()

    def status(self, data):
        busy = listener_busy(data)
        self.use.setEnabled(not busy and self.stages is not None)
        self.reason.setText("Wait for the listener to finish its pending phrases." if busy else "")

    def describe(self):
        name = self.picker.currentData()
        self.stages = None
        self.edit.setEnabled(bool(name))
        self.script.setEnabled(bool(name))
        try:
            if name and name == self.unavailable:
                self.edit.setEnabled(False)
                self.script.setEnabled(False)
                raise ValueError("Active pipeline unavailable here. Select a different pipeline explicitly.")
            stages = preset_stages(self.home.presets / name) if name else ()
            self.stages = stages
            action = bool(stages and stages[-1].suffix == ".action")
            keys = [s.name for s in stages]
            self.detail.setText("   →   ".join(keys[:7]) + ("  …" if len(keys) > 7 else "")
                                if keys else "No filters. Pass through the recognized words.")
            self.method.setEnabled(not action)
            self.delivery.setText("This pipeline ends in an action. It will not paste automatically or save a history entry."
                                  if action else "Used by all text pipelines. A final action bypasses this method.")
            self.status(self.session.data)
        except (OSError, ValueError) as error:
            self.detail.setText(str(error))
            self.method.setEnabled(False)
            self.use.setEnabled(False)

    def new(self):
        name, ok = QInputDialog.getText(self, "New pipeline", "Pipeline name")
        if ok:
            try:
                with chain.lock(self.home):
                    target = library.new_path(self.home, name)
                    target.mkdir(mode=0o700)
                self.load(name)
                self.editor()
            except (OSError, ValueError) as exc:
                self.shell.warn(str(exc))

    def activate(self):
        name, method = self.picker.currentData(), self.method.currentData()
        if self.stages is None:
            return
        if self.stages and isinstance(self.stages[0], Luna):
            from .luna import disclosure
            stage = self.stages[0]
            if not self.confirm(f"Use {name} with Luna?", disclosure(stage.mode, stage.repairs, stage.context)):
                return
        action = bool(self.stages and self.stages[-1].suffix == ".action")
        if action and not self.confirm(
                "Enable the final action?", "The last step runs a command instead of pasting text. "
                "An active phrase listener can apply this to speech already recorded and awaiting delivery."):
            return
        if listener_busy(self.session.data):
            self.shell.warn("Wait for the listener to finish before changing the pipeline.")
            return
        selected = False
        try:
            with chain.lock(self.home):
                if name and self.stages != preset_stages(self.home.presets / name):
                    self.describe()
                    raise ValueError("This pipeline changed. Review its steps before selecting it again.")
                if not action and method not in self.home.input_names():
                    raise ValueError("This delivery method is unavailable. Reopen the picker to refresh it.")
                self.home.select_preset(name)
                selected = True
                if not action and method != self.home.input_method():
                    self.home.select_input(method)
        except (OSError, ValueError) as error:
            self.session.saved.emit()
            self.shell.warn(f"Pipeline changed, delivery method unchanged. {error}" if selected else str(error))
            return
        self.saved("Active pipeline · " + pipeline_name(name))

    def editor(self, *, python=False):
        from .timeline import Timeline
        if self.edit.isEnabled() and (name := self.picker.currentData()):
            self.shell.open(Timeline, name, self, python=python)

    def launch(self, args):
        command = [COMMAND, "--config", str(self.session.config), "--state", str(self.session.state),
                   "--runtime", str(self.session.runtime), *args]

        def start():
            if args[0] == "studio":
                chain.load(self.home, args[-1])
            detach(command)

        self.run(start, lambda _: self.shell.notify("Starting Filter Studio…" if args[0] == "studio"
                                                   else "Starting the classic manager…"))

    def studio(self, python, name=None):
        if name := name or self.picker.currentData():
            self.launch(["studio", *(["--python"] if python else []), "--", name])

    def classic(self):
        self.launch(["filters", "--classic"])
