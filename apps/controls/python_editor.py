"""Edit a function or a legacy executable. Saving the script and publishing a chain are separate."""
from pathlib import Path
from threading import Event

from PySide6.QtCore import Qt
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QLineEdit

from .code_edit import PythonText
from .gallery import plain
from .language import Language
from .pipelines import listener_busy
from .sample import Sample
from .syntax import Syntax
from .theme import Button, Choice, GOLD, MINT, MUTED, SKY, caption, label, line, note
from .ui import Page
from ..filter_studio import nodes


class PythonEditor(Page):
    title = "Filter Studio   /   Python"
    width_hint = 974
    height_hint = 942
    hint = "Ctrl S   Save      Ctrl Enter   Try sample      Ctrl Space   Complete      F8   Next issue"

    def __init__(self, shell, timeline, step):
        super().__init__(shell)
        self.timeline = timeline
        self.draft = timeline.draft
        self.revision = self.draft.doc["revision"]
        self.stage = None
        self.original = self.original_name = ""
        self.busy = self.saving = self.copying = False
        self.invalidation = None
        self.function = True
        self.lossy = False
        self.items = [None, *nodes.scripts(self.draft.doc)]
        self.picker = Choice("Python filters")
        self.picker.fill([("New filter", 0)] + [
            (("This pipeline" if item["type"] == "file" else "Library") + "   /   " + item["name"], index)
            for index, item in enumerate(self.items[1:], 1)])
        self.picker.activated.connect(self.choose)
        self.name = QLineEdit()
        self.name.setPlaceholderText("Name the script, e.g. tidy.py")
        self.name.setAccessibleName("Python filename")
        self.name.setMaxLength(220)
        self.name.textChanged.connect(self.status)
        self.clone = Button("Save a copy…", self.duplicate)
        self.body.addLayout(line(label("Python filter", 21, weight=500), None, (self.picker, 2), self.clone))
        self.adapter = label("", 14, SKY)
        self.badge = label("", 14, MINT, 500)
        self.body.addLayout(line((self.name, 1), self.adapter, self.badge, gap=16))
        self.initial = self.code = PythonText()
        self.body.addWidget(self.code, 1)
        self.vim = Button("Vim keys", self.toggle_vim)
        self.vim.setCheckable(True)
        self.vim.setToolTip("Esc · Normal mode      i a A I o O · Insert      hjkl w b e 0 $ gg G · Move\n"
                             "x dd · Delete      yy p P · Copy and paste lines      u Ctrl+R · Undo and redo")
        self.mode = label("Edit", 13, MINT, 600)
        self.caret = label("", 13, MUTED)
        self.parser = label("Python", 13, MUTED)
        self.check = label("", 13, SKY)
        self.body.addLayout(line(self.vim, self.mode, self.caret, None, self.parser, self.check, gap=16))
        self.problem = Button("", self.jump, "link", name="Go to diagnostic")
        self.problem.hide()
        self.body.addWidget(self.problem)
        self.sample = Sample(self)
        self.detail = note("")
        self.add_step = Button("Add to draft", self.add_existing)
        self.save_only = Button("Save only", lambda: self.save(add=False))
        self.save_script = Button("Save && add", self.save, "primary")
        self.body.addLayout(line((self.detail, 1), self.add_step, self.save_only, self.save_script))
        self.colors = Syntax(self.code, self)
        self.colors.parser.connect(self.parser.setText)
        self.language = Language(self.code)
        self.language.status.connect(self.check.setText)
        self.language.notice.connect(shell.notify)
        self.language.problem.connect(self.diagnostic)
        self.code.mode_changed.connect(self.mode.setText)
        self.code.warning.connect(shell.warn)
        self.code.cursorPositionChanged.connect(self.position)
        self.code.document().modificationChanged.connect(self.status)
        self.session.changed.connect(self.status)
        for key, action in (("Ctrl+S", self.save), ("Ctrl+Return", self.sample.run),
                            ("Ctrl+Enter", self.sample.run), ("F8", self.jump)):
            shortcut = QShortcut(QKeySequence(key), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(action)
        self.set_source(None, nodes.STARTER)
        if step:
            self.choose(self.items.index(step))

    def shown(self):
        super().shown()
        self.language.start()

    def dispose(self):
        super().dispose()
        self.sample.close()
        self.colors.timer.stop()
        self.language.stop()

    def toggle_vim(self):
        self.code.set_vim(self.vim.isChecked())

    def position(self):
        c = self.code.textCursor()
        self.caret.setText(f"Ln {c.blockNumber()+1}   Col {c.positionInBlock()+1}")

    def diagnostic(self, message):
        self.problem.setToolTip(message)
        self.problem.setVisible(bool(message))
        if message:
            brief = message.splitlines()[0].replace("&", "&&")
            self.problem.setText(self.problem.fontMetrics().elidedText(brief, Qt.ElideRight, 655) + "    ·    F8")

    def jump(self):
        self.language.jump()

    @property
    def dirty(self):
        return self.copying or self.name.text() != self.original_name or self.code.document().isModified()

    def can_leave(self):
        if self.saving:
            self.shell.notify("Finishing the script save…")
            return False
        return not self.dirty or self.confirm("Discard these Python changes?", "Your last saved file will stay on disk.")

    def status(self, *_):
        if not hasattr(self, "save_script"):
            return
        existing = self.stage is not None
        busy = not self.session.data or bool(self.session.data.get("queue")) or listener_busy(self.session.data)
        if busy and self.invalidation is not None:
            self.invalidation.set()
        self.badge.setText("Saving…" if self.saving else "Loading…" if self.busy else
                           "Unsaved" if self.dirty else "Saved" if existing else "New")
        self.save_script.setText("Update script" if existing else "Save && add")
        self.save_only.setVisible(not existing)
        self.add_step.setVisible(existing)
        self.add_step.setEnabled(existing and not self.dirty)
        self.clone.setEnabled(existing)
        self.name.setReadOnly(existing)
        ready = self.name.text().strip() and not self.busy and (not existing or (self.dirty and not busy))
        self.save_script.setEnabled(bool(ready))
        self.save_only.setEnabled(bool(ready))
        if self.lossy:
            message = "This script contains Unicode separators. Editing converts them to newlines and can change code."
        elif self.copying:
            message = "Copies include only this file. Prompts and other companion files stay in the original folder."
        elif not existing:
            message = "Save a library script. Adding it changes this draft until you save the pipeline."
        elif not self.session.data:
            message = "Waiting for recorder status. You can save a copy while offline."
        elif busy:
            message = "Return to the original window for the paste. Update the script after dictation finishes."
        else:
            message = "Updating this file affects every pipeline using it. Save a copy to experiment."
        self.detail.setText(message)

    def set_source(self, stage, source):
        self.original, self.stage = source, stage
        self.copying = False
        self.picker.setCurrentIndex(self.items.index(stage))
        self.original_name = stage["name"] if stage else ""
        self.name.setText(self.original_name)
        body = nodes.function_body(source)
        self.function = body is not None
        self.adapter.setText("Function   ·   str → str" if self.function else "Full script   ·   stdin → stdout")
        displayed = body if self.function else source
        self.code.setPlainText(displayed)
        self.lossy = plain(self.code) != displayed
        self.code.document().setModified(False)
        self.code.set_normal(self.vim.isChecked())
        self.sample.reset()
        self.position()
        self.status()

    def choose(self, index):
        if self.busy or not 0 <= index < len(self.items):
            return
        target = self.items[index]
        self.picker.setCurrentIndex(self.items.index(self.stage))
        if target == self.stage and target is not None:
            return
        if not self.can_leave():
            return
        if not target:
            self.set_source(None, nodes.STARTER)
            self.code.setFocus()
            return
        self.freeze()

        def loaded(data):
            self.set_source(target, data["source"])

        self.run(lambda: nodes.request(self.home, self.timeline.name, "open", {"stage": target}),
                 loaded, finally_=self.thaw)

    def duplicate(self):
        if self.stage is None or self.busy:
            return
        stem = Path(self.stage["name"]).stem
        self.stage = None
        self.picker.setCurrentIndex(0)
        self.copying = True
        self.name.setText(stem + "-copy.py")
        self.status()
        self.name.setFocus()
        self.name.setSelection(0, len(stem)+5)

    def source(self):
        if self.lossy:
            if not self.code.document().isModified():
                return self.original
            if not self.confirm("Convert Unicode separators to ordinary newlines?",
                                "This can split strings or end a comment early, making previously commented text "
                                "executable. Cancel to leave the file untouched and edit with Neovim."):
                return None
        text = plain(self.code)
        if not text.strip():
            self.shell.warn("Write a filter before running or saving.")
            return None
        try:
            if self.function:
                compile(text, "filter.py", "exec")
                return nodes.executable(text)
            return text
        except (ValueError, SyntaxError) as exc:
            self.shell.warn(str(exc))
            return None

    def freeze(self, saving=False):
        self.busy, self.saving = True, saving
        self.sample.stop()
        self.inner.setEnabled(False)
        self.status()

    def thaw(self):
        self.invalidation = None
        self.busy = self.saving = False
        self.inner.setEnabled(True)
        self.status()
        self.code.setFocus()

    def add_existing(self):
        if self.stage is not None and not self.busy and not self.dirty:
            self.shell.back()
            self.timeline.accept(self.draft, self.stage)

    def save(self, *, add=True):
        if self.busy:
            return
        self.status()
        if not self.save_script.isEnabled():
            if not self.name.text().strip():
                self.name.setFocus()
                self.shell.notify("Choose a name for the new Python filter.", GOLD)
            return
        source = self.source()
        if source is None:
            return
        name = self.name.text().strip()
        if self.stage is not None:
            add = False
            if not self.confirm(f"Update {name} everywhere?",
                                "This changes the executable on disk immediately, even if you discard the timeline."):
                return
            self.status()
            if not self.save_script.isEnabled():
                return
        elif not name.endswith(".py"):
            name += ".py"
        body = {"name": name, "revision": self.revision, "stage": self.stage,
                "original": self.original, "source": source}
        self.invalidation = invalidated = Event() if self.stage else None
        self.freeze(saving=True)

        def saved(result):
            self.original = source
            self.copying = self.saving = False
            self.original_name = self.name.text()
            self.code.document().setModified(False)
            self.shell.back()
            self.timeline.script_saved(self.draft, result, add)

        self.run(lambda: nodes.request(self.home, self.timeline.name, "save", body,
                                       recover=True, invalidated=invalidated), saved, finally_=self.thaw)
