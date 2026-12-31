"""Edit the scripts and prompts that a pipeline uses, with their owners in sight.

Each owner's files are saved together, and never the order of the steps. That belongs to the timeline.
"""
from dataclasses import replace
from pathlib import Path

from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QKeySequence, QShortcut
from PySide6.QtWidgets import QFrame, QLineEdit, QSizePolicy, QSplitter, QWidget

from . import script_files
from .insertion import bind_insert
from .sample import Sample
from .script_compare import Differences
from .script_editor import services
from .script_files import OTHER, OWN, ScriptFile, Survey, make_change
from .script_list import FileList, name_group
from .script_model import ModelForm
from .script_send import make_scroll
from .theme import Button, Choice, GOLD, MINT, MUTED, box, label, line, note, panel
from .ui import Page
from ..editor import CodeEditor
from ..filter_studio import nodes
from ...shape.filters import source_files

NARROW = 1000  # Pixels, below which the list of files becomes a menu.
RETRY = 2000   # Milliseconds between two tries to save while a recording holds the files.


class OpenFile:
    """A file that was opened, with the edits that are not saved yet."""

    def __init__(self, file, original, text=None):
        self.file, self.text = file, text
        self.copied = None  # The file that this new one is a copy of.
        self.keep(original)
        if text is None:
            self.text = self.saved

    def keep(self, original):
        """This is on disk now, or nothing is with None."""
        self.original = original
        self.saved = script_files.unwrap(original or '') if self.file.kind == 'python' else original or ''

    @property
    def edited(self):
        return self.text != self.saved

    @property
    def is_new_script(self):
        return self.original is None and self.file.kind == 'python' and not self.file.exists


class PythonEditor(Page):
    width_hint = 1180
    height_hint = 860
    hint = ':w  or  Ctrl S   Save      F5   Try      F6   Next pane      F8   Next problem      Ctrl K   Find a file'

    def __init__(self, shell, timeline=None, step=None, *, file=None, filename=None):
        """Open the script of a step, a file as (owner, name), or without either a new script."""
        super().__init__(shell)
        self.timeline = timeline
        if filename and not file:
            file = (step['name'] if step and step['type'] == 'preset' else timeline.name), filename
        self.pipeline = timeline.name if timeline else file[0]
        self.title = f'{self.pipeline}   /   Scripts and prompts'
        self.survey = Survey(self.pipeline)
        self.open_files, self.current = {}, None
        self.busy = self.saving = self.leaving = False
        self.waiting = None  # A save that waits for a recording, as a function that tries it again.
        self._build()
        self._connect()
        self.load(file or step)

    # Layout ------------------------------------------------------------------------------------

    def _build(self):
        self.body.setAlignment(Qt.Alignment())
        self.body.setSpacing(9)
        self.heading = label('', 21, weight=500)
        self.picker = Choice('Script or prompt')  # Names the file instead of the heading in a narrow window.
        self.name = QLineEdit()
        self.name.setPlaceholderText('Name it, such as tidy.py')
        self.name.setAccessibleName('Name of the new script')
        self.name.setMaxLength(200)
        self.place = Choice('Who can use the new script')
        self.badge = label('', 14, GOLD, 500)
        self.clone = Button('Save a copy…', self.duplicate)
        self.add_step = Button('Add as a step', self.add_existing)
        self.save_only = Button('Save only', lambda: self.save(add=False))
        self.save_script = Button('Save', self.press_save, 'primary')
        self.body.addLayout(line(self.heading, (self.picker, 2), (self.name, 3), (self.place, 3), self.badge, None,
                                 self.add_step, self.clone, self.save_only, self.save_script))
        self.detail = note('')
        self.body.addWidget(self.detail)

        self.files = FileList()
        shared = services(self.shell)
        self.initial = self.code = CodeEditor(shared, vim=getattr(shared, 'wants_vim', True))
        self.code.surface.setAccessibleName('Text of the script or prompt')
        frame = QFrame()
        frame.setObjectName('panel')
        box(frame, vertical=True, margin=6).addWidget(self.code)

        side = QWidget()
        column = box(side, vertical=True, gap=10)
        self.form = ModelForm()
        self.form_panel = QWidget()
        inner = panel(box(self.form_panel, vertical=True), margin=13)
        inner.addWidget(self.form)
        self.form_panel.hide()
        column.addWidget(self.form_panel)
        self.sample = Sample(self, column)

        self.work = QSplitter(Qt.Horizontal)
        self.work.setChildrenCollapsible(False)
        for widget, width, stretch in ((self.files, 170, 0), (frame, 320, 1), (make_scroll(side), 250, 0)):
            widget.setMinimumWidth(width)
            self.work.addWidget(widget)
            self.work.setStretchFactor(self.work.count() - 1, stretch)
        self.work.setSizes([225, 620, 290])
        self.work.setMinimumHeight(200)
        self.work.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Ignored)  # It takes what is left, and asks for nothing.
        self.body.addWidget(self.work, 1)

        self.insert = bind_insert(self, self.code, self.identify)
        self.insert_button = Button('Insert dictation', self.insert)
        self.insert_button.setToolTip('Ctrl+Shift+I puts the waiting or the last dictation at the cursor.')
        self.insert_button.setFocusPolicy(Qt.NoFocus)  # The text has to keep the cursor.
        self.vim = Button('Vim keys', self.toggle_vim)
        self.vim.setCheckable(True)
        self.vim.setChecked(self.code.wants_vim)
        self.told = note('')
        self.body.addLayout(line(Button('+   New script', self.start_new), self.insert_button, self.vim, (self.told, 1)))

    def _connect(self):
        self.follow = QTimer(self, singleShot=True, interval=200)
        self.follow.timeout.connect(self.show_model)
        self.retry = QTimer(self, singleShot=True, interval=RETRY)
        self.retry.timeout.connect(self.try_again)
        self.code.changed.connect(self.note_change)
        self.code.modified_changed.connect(self.status)
        self.code.save_requested.connect(self.save)
        self.code.close_requested.connect(self.close_file)
        self.name.textChanged.connect(self.status)
        self.place.activated.connect(self.choose_place)
        self.files.chosen.connect(self.choose)
        self.picker.activated.connect(lambda row: self.choose(self.picker.itemData(row)))
        self.form.chosen.connect(self.change_model)
        self.form.prompt_wanted.connect(self.open_prompt)
        self.session.changed.connect(self.follow_recorder)
        for key, action in (('Ctrl+S', self.save), ('F5', self.sample.run), ('Ctrl+Return', self.sample.run),
                            ('Ctrl+Enter', self.sample.run), ('F6', self.next_pane)):
            shortcut = QShortcut(QKeySequence(key), self)
            shortcut.setContext(Qt.WidgetWithChildrenShortcut)
            shortcut.activated.connect(action)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        narrow = self.width() < NARROW
        self.files.setVisible(not narrow)
        self.picker.setVisible(narrow)
        self.heading.setVisible(not narrow)

    def shown(self):
        super().shown()
        self.status()

    def dispose(self):
        super().dispose()
        self.follow.stop()
        self.retry.stop()
        self.waiting = None
        self.sample.close()
        self.code.dispose()

    def find(self):
        """Ctrl+K: look for a file."""
        if self.files.isVisible():
            self.files.search.setFocus()
            self.files.search.selectAll()
        else:
            self.picker.setFocus()
            self.picker.showPopup()

    def next_pane(self):
        panes = [self.files.rows if self.files.isVisible() else self.picker, self.code.surface,
                 self.form.model if self.form_panel.isVisible() else None, self.sample.input]
        panes = [pane for pane in panes if pane]
        here = next((index for index, pane in enumerate(panes) if pane.hasFocus() or pane.isAncestorOf(
            self.focusWidget() or self)), 0)
        panes[(here + 1) % len(panes)].setFocus()

    def toggle_vim(self):
        self.code.services.wants_vim = self.vim.isChecked()  # For the next page of this window too.
        self.code.set_vim(self.vim.isChecked())
        self.code.setFocus()

    def identify(self):
        """Which document the cursor is in, so that a dictation cannot end up in another one."""
        return self.current and (*self.current.file.key, self.current.original)

    # State -------------------------------------------------------------------------------------

    @property
    def stage(self):
        """The step of the script on screen, or None for a new one."""
        return self.current.file.stage if self.current and not self.current.is_new_script else None

    @property
    def edited(self):
        """The files with edits that are not saved."""
        return [entry for entry in self.open_files.values() if (
            self.code.modified if entry is self.current else entry.edited)
            or entry.is_new_script and entry is self.current and self.name.text().strip()]

    @property
    def dirty(self):
        return bool(self.edited)

    def find_partners(self, entry):
        """The edited files that are saved together with this one."""
        return [other for other in self.edited if other.file.owner == entry.file.owner and not other.is_new_script]

    def can_leave(self):
        if self.saving:
            self.shell.notify('Finishing the save…')
            return False
        edited = self.edited
        names = script_files.join_names([entry.file.name or 'the new script' for entry in edited])
        if edited and not self.confirm(f'Discard the changes in {names}?', 'What was saved before stays as it is.'):
            return False
        self.stop_waiting()
        return True

    def describe_new(self):
        entry = self.current
        where = (f'It goes into presets/{self.pipeline}, for this pipeline only.' if entry.file.group == OWN else
                 'It goes into presets, where every pipeline can use it.')
        if entry.copied and entry.file.group != OWN and entry.copied.prompt and entry.copied.is_shared:
            return where + ' Its prompt is copied with it.'
        if entry.copied and entry.copied.prompt:
            return where + f' It reads the same {entry.copied.prompt}.'
        if entry.copied:
            return where + ' Other files that the script reads are not copied.'
        return where + (' Save the pipeline afterwards to use the new step.' if self.timeline else '')

    def name_save(self):
        """What the main button does."""
        if self.waiting:
            return 'Stop waiting'
        if self.saving:
            return 'Saving…'
        entry = self.current
        if entry and entry.is_new_script:
            if not self.timeline:
                return 'Save'
            return 'Save and use it here' if self.find_replaced(entry) is not None else 'Save and add'
        reach = len(entry.file.users) if entry else 0
        return f'Save for all {reach}' if reach > 1 and entry.file.group != OWN else 'Save'

    def status(self, *_):
        """Show what is open, whose it is and what can be done with it."""
        entry, survey = self.current, self.survey
        file, new = entry and entry.file, bool(entry and entry.is_new_script)
        edited = self.edited
        idle = bool(entry) and not self.busy and not self.saving and not self.waiting
        self.heading.setText('New script' if new else file.name if file else 'Loading…' if self.busy else 'Nothing open')
        self.name.setVisible(new)
        self.place.setVisible(new)
        self.badge.setVisible(not new or self.width() >= NARROW)
        self.badge.setText('' if not entry else 'Not saved yet' if new else
                           f'{len(edited)} files edited' if len(edited) > 1 else 'Edited' if edited else
                           'In use' if file.active else '')
        self.badge.setStyleSheet(f'background:transparent; color:{GOLD if edited or new else MINT}')
        self.save_script.setText(self.name_save())
        self.save_script.setEnabled(bool(self.waiting) or idle and (new or bool(self.find_partners(entry))))
        self.save_only.setVisible(new and bool(self.timeline))
        self.save_only.setEnabled(idle)
        self.clone.setVisible(bool(file) and not new and file.kind == 'python')
        self.clone.setEnabled(idle)
        self.add_step.setVisible(bool(self.timeline and file) and not new and file.can_be_step)
        self.add_step.setEnabled(idle and not self.code.modified)
        self.add_step.setText('Add again' if file and file.steps else 'Add as a step')
        if self.waiting:
            detail, color = 'Waiting for the recording to finish, because it still uses these files. Then this is saved.', GOLD
        elif new:
            detail, color = self.describe_new(), MUTED
        elif file:
            detail, color = f'{file.path}    {file.tell_owner()}. {file.tell_reach()}', MUTED
        else:
            detail, color = '', MUTED
        self.detail.setText(detail)
        self.detail.setStyleSheet(f'background:transparent; color:{color}')
        listed = tuple(other.file for other in self.open_files.values() if other.is_new_script) + survey.files
        self.files.show_files(listed, self.pipeline, file and file.key, {other.file.key for other in edited})
        self.picker.fill([(f'{other.name or "New script"}   ·   {name_group(other, self.pipeline)}', other)
                          for other in listed if other.editable])
        self.picker.setCurrentIndex(next((row for row in range(self.picker.count()) if file and
                                          self.picker.itemData(row).key == file.key), -1))

    def note_change(self):
        """The text on screen is different."""
        if self.waiting:
            self.stop_waiting()
            self.shell.notify('Not saved yet, because you changed the text while it waited.', GOLD)
        self.sample.reset()
        self.follow.start()
        self.status()

    # Opening -----------------------------------------------------------------------------------

    def load(self, target=None):
        """List the files again, and open one of them or a new script."""
        self.busy = True
        self.status()
        steps = self.steps

        def listed(survey):
            self.take_survey(survey)
            found = target and (survey.find_step(target) if isinstance(target, dict) else survey.find(target))
            self.busy = False
            if found:
                self.choose(found)
            else:
                if target:
                    self.shell.warn('That file is no longer there, or cannot be edited here.')
                self.start_new()

        self.run(lambda: script_files.survey(self.home, self.pipeline, steps), listed, finally_=self.finish_loading)

    def finish_loading(self):
        if not (self.current is None and self.survey.files):  # Otherwise the first file is still on its way.
            self.busy = False
        self.status()

    @property
    def steps(self):
        return list(self.timeline.draft.steps) if self.timeline else None

    def take_survey(self, survey):
        """Who uses what may be different now. Open files keep their edits."""
        self.survey = survey
        for key, entry in self.open_files.items():
            if fresh := survey.find(key):
                entry.file = fresh
        self.place.fill([(f'Only in {self.pipeline}', OWN)] * survey.has_folder + [('Shared with all pipelines', OTHER)],
                        self.current.file.group if self.current else None)

    def keep_text(self, then):
        """Do something once the open file has all that was typed into it."""
        entry = self.current

        def keep(text):
            if text is None:
                self.shell.warn('The editor had to catch up. Please try that again.')
                self.saving = False
                self.status()
                return
            if entry is self.current:
                entry.text = text
            then()

        if entry:
            self.code.read(keep)
        else:
            then()

    def choose(self, file):
        """Open a file of the list. What was typed into the one on screen is kept."""
        if self.busy or self.saving or not file:
            return
        if not file.editable:
            self.shell.notify(f'{file.name} cannot be edited here: {file.tell_role()}.', GOLD)
        elif self.current and self.current.file.key == file.key:
            self.code.setFocus()
        else:
            self.keep_text(lambda: self.open_file(file))

    def open_file(self, file, then=None):
        """Show a file, or with `then` only read it and go on."""
        proceed = then or self.show_file
        if file.key in self.open_files:
            proceed(self.open_files[file.key])
            return
        self.busy = True
        self.status()

        def loaded(source):
            self.busy = False
            entry = self.open_files[file.key] = OpenFile(file, source)
            proceed(entry)

        def finish():
            self.busy = False
            self.status()

        self.run(lambda: script_files.read(self.home, file), loaded, finally_=finish)

    def show_file(self, entry):
        file = entry.file
        try:
            self.code.open(entry.text, 'python' if file.kind == 'python' else 'markdown', file.name or 'script.py')
        except ValueError as problem:
            self.shell.warn(f'{file.name}: {problem}')
            del self.open_files[file.key]
            return
        self.code.mark_saved(entry.saved)
        self.current = entry
        self.sample.reset()
        self.show_model()
        self.status()
        if self.shell.current is self:
            self.code.setFocus()

    def start_new(self):
        """A new script. One that was started before comes back."""
        if self.busy or self.saving:
            return
        started = next((entry for entry in self.open_files.values() if entry.is_new_script), None)
        group = OWN if self.survey.has_folder else OTHER

        def show():
            entry = started or self.add_new(nodes.FUNCTION, group)
            self.show_file(entry)
            self.name.setFocus()

        self.keep_text(show)

    def add_new(self, text, group, copied=None):
        file = ScriptFile(self.pipeline, '', 'python', group, in_folder=group == OWN, exists=False)
        entry = self.open_files[file.key] = OpenFile(file, None, text)
        entry.copied = copied
        if not copied:
            entry.saved = text  # The example that it starts with is no work that could be lost.
        self.name.clear()
        self.place.fill([(self.place.itemText(row), self.place.itemData(row)) for row in range(self.place.count())], group)
        return entry

    def choose_place(self, _):
        group = self.place.currentData()
        self.current.file = replace(self.current.file, group=group, in_folder=group == OWN)
        self.sample.reset()
        self.status()

    def duplicate(self):
        """Turn what is on screen into a new script. The original keeps what was saved."""
        if self.busy or self.saving or not self.current or self.current.is_new_script:
            return
        original = self.current.file

        def show():
            # A shared prompt is named after its script, so the two can only be copied together, and stay shared.
            # The other way round, a script that reads system-prompt.md has to stay beside it.
            own = self.survey.has_folder and not (original.prompt and original.is_shared)
            if original.prompt and not original.is_shared and original.group != OWN:
                self.shell.warn(f'{original.name} reads {original.prompt} in {original.owner}. Copy that whole pipeline '
                                'instead, or edit it there.')
                return
            if not self.make_room():
                return
            text, self.current.text = self.current.text, self.current.saved
            copy = self.add_new(text, OWN if own else OTHER, original)
            self.show_file(copy)
            stem = Path(original.name).stem
            self.name.setText(f'{stem}-copy.py')
            self.name.setFocus()
            self.name.setSelection(0, len(stem) + 5)

        self.keep_text(show)

    def open_prompt(self):
        script = self.find_subject()
        if script and (prompt := self.survey.find((script.owner, script.prompt))):
            self.choose(prompt)

    # The model form ------------------------------------------------------------------------------

    def find_subject(self):
        """The script that is being worked on: the one on screen, or the one that reads the prompt on screen."""
        file = self.current and self.current.file
        return file and self.survey.find_script(file)

    def show_model(self):
        """Fill the form from the draft, so that it and the code always agree."""
        script = self.find_subject()
        entry = script and self.open_files.get(script.key)
        details = script and script.model
        if entry:
            details = source_files.model_info(self.code.text() if entry is self.current else entry.text)
        self.form_panel.setVisible(bool(details))
        self.sample.offer(details and details['provider'])
        if details:
            self.form.show_details(details, prompt='' if self.current.file.kind == 'prompt' else script.prompt)

    def change_model(self, changes):
        """Write other settings into the script, as one step that can be undone."""
        script = self.find_subject()
        if not script or self.busy or self.saving:
            return

        def change(entry):
            try:
                text, remark = script_files.configure(entry.text, changes)
            except ValueError as problem:
                self.show_model()
                self.form.tell(str(problem), problem=True)
                return
            entry.text = text
            if entry is self.current:
                self.code.replace_all(text)
            self.show_changed_model(entry, remark)

        self.keep_text(lambda: self.open_file(script, change))

    def show_changed_model(self, entry, remark):
        details = source_files.model_info(entry.text)
        self.form.show_details(details, prompt='' if self.current.file.kind == 'prompt' else entry.file.prompt)
        self.form.tell(remark or f'Not saved yet. This is in {entry.file.name}.')
        self.sample.reset()
        self.status()

    # Trying --------------------------------------------------------------------------------------

    def make_source(self, entry):
        """What a file would be on disk, or None after showing what is wrong with it."""
        if entry.file.kind != 'python':
            return entry.text
        mistake = script_files.find_mistake(entry.text)
        if mistake:
            if entry is not self.current:
                self.show_file(entry)
            self.code.go_to(mistake[0])
            self.shell.warn(f'{entry.file.name or "New script"}, line {mistake[0] + 1}: {mistake[1]}')
            return None
        try:
            return script_files.wrap(entry.text)
        except ValueError as problem:
            self.shell.warn(str(problem))
            return None

    def name_draft(self):
        """A free name for trying a script that may not have one yet."""
        name = self.name.text().strip() or 'new-script'
        name += '' if name.endswith('.py') else '.py'
        while self.survey.find((self.pipeline, name)):
            name = f'new-{name}'
        return name

    def prepare_trial(self, then):
        """Give `then` the script to try, and the drafts that belong to it."""
        def ready():
            script = self.find_subject()
            entry = script and self.open_files.get(script.key)
            if not script:
                self.shell.notify('Open a script to try it. Nothing here reads this prompt.', GOLD)
                return
            changes = [make_change(other.file.name, other.original, other.text) for other in self.open_files.values()
                       if other.file.owner == script.owner and other.file.kind == 'prompt' and other.edited]
            if entry and (entry.edited or entry.is_new_script):
                source = self.make_source(entry)
                if source is None:
                    return
                if entry.is_new_script:
                    script = replace(script, name=self.name_draft())
                changes.insert(0, make_change(script.name, entry.original, source))
            then(script, changes)

        if not self.busy and not self.saving:
            self.keep_text(ready)

    def prepare_request(self, sample, then):
        """Give `then` what a real test would send. This sends nothing."""
        def ready():
            script = self.find_subject()
            entry = script and self.open_files.get(script.key)
            source = self.make_source(entry) if entry else None
            if not script or entry and source is None:
                return
            prompts = {other.file.name: other.text for other in self.open_files.values()
                       if other.file.owner == script.owner and other.file.kind == 'prompt'}
            self.run(lambda: script_files.build_request(self.home, script, source, prompts, sample), then,
                     failed=self.sample.fail)

        if not self.busy and not self.saving:
            self.keep_text(ready)

    # Saving --------------------------------------------------------------------------------------

    def press_save(self):
        if self.waiting:
            self.stop_waiting()
            self.shell.notify('Not saved. Your text is still here.', GOLD)
        else:
            self.save()

    def save(self, *, add=True):
        """Save the file on screen with the others of its owner that were edited."""
        if self.busy or self.saving or self.waiting or not self.current:
            return
        self.saving = True
        self.status()
        self.keep_text(lambda: self.save_new(add) if self.current.is_new_script else self.save_edited())

    def give_up(self, message=''):
        """Nothing was saved, and the text is still there."""
        self.saving = self.leaving = False
        if message:
            self.shell.warn(message)
        self.status()

    @property
    def known(self):
        """What the timeline shows, as every kind of save needs it."""
        return {'steps': self.steps, 'known': self.timeline.draft.doc if self.timeline else None}

    def save_edited(self):
        entries = self.find_partners(self.current)
        changes = []
        for entry in entries:
            source = self.make_source(entry)
            if source is None:
                self.give_up()
                return
            changes.append(make_change(entry.file.name, entry.original, source))
        if not entries:
            self.saving = False
            self.status()
            self.shell.notify('Nothing to save.')
            self.leave_if_asked()
            return
        owner, texts = self.current.file.owner, [entry.text for entry in entries]
        stage = self.current.file.stage if self.current.file.kind == 'python' and self.current.file.group != 'linked' else None

        def saved(outcome):
            for entry, change, text in zip(entries, changes, texts):
                entry.keep(change['source'])
                if entry is self.current:
                    self.code.mark_saved(text)
            self.take_survey(outcome.survey)
            names = script_files.join_names([entry.file.name for entry in entries])
            self.tell_timeline(outcome, stage, f'Saved {names}' + (
                ' · Used from your next recording' if entries[0].file.active else ''))

        known = self.known
        self.publish(lambda: script_files.save(self.home, self.survey, owner, changes, **known), saved, entries)

    def publish(self, task, saved, entries):
        """Save in the background. If a recording holds the files, wait for it."""
        self.saving, self.waiting = True, None
        self.status()

        def done(outcome):
            self.saving = False
            if outcome.kind == 'busy':
                self.waiting = lambda: self.publish(task, saved, entries)
                self.retry.start()
            elif outcome.kind == 'changed':
                self.leaving = False
                self.take_survey(outcome.survey)
                self.show_conflict(outcome, entries)
            else:
                saved(outcome)
                self.show_model()
            self.status()
            if outcome.kind == 'saved':
                self.leave_if_asked()

        self.run(task, done, failed=self.give_up)

    def stop_waiting(self):
        self.waiting = None
        self.leaving = False
        self.retry.stop()
        self.status()

    def try_again(self):
        if self.waiting and not self.saving:
            self.waiting()

    def follow_recorder(self, data):
        if self.waiting and not data.get('queue') and data.get('state') == 'idle':
            self.try_again()

    def show_conflict(self, outcome, entries):
        """Someone else was faster. Keep the edits and show what is different."""
        entry = next((entry for entry in entries if entry.file.name in outcome.theirs), None)
        if entry is None:
            self.shell.warn('Not saved: other pipelines use this now, or it is used in another way. Look at who uses it, '
                            'and save again.')
            return
        theirs = outcome.theirs[entry.file.name]

        def keep():
            if entry.file.owner not in self.survey.owners:
                self.start_over(entry)
                return
            entry.keep(theirs)
            self.show_file(entry)
            self.shell.notify('Your text is kept. ' + (
                'Saving writes the file again.' if theirs is None else 'Saving replaces the other version.'))

        def take():
            entry.keep(theirs)
            entry.text = entry.saved
            self.show_file(entry)

        shown = theirs if theirs is None or entry.file.kind != 'python' else script_files.unwrap(theirs)
        self.shell.open(Differences, entry.file.path, entry.text, shown, keep, take)

    def start_over(self, entry):
        """The shared script or the pipeline that this file was in is gone. Keep the text as a new script."""
        if entry.file.kind != 'python':
            self.shell.warn(f'{entry.file.owner} is gone, so this prompt has no place. Copy the text if you need it.')
        elif self.make_room():
            del self.open_files[entry.file.key]
            fresh = self.add_new(entry.text, OTHER)
            fresh.saved = ''
            self.show_file(fresh)
            self.name.setText(entry.file.name)

    def make_room(self):
        """There is one new script at a time. Ask before another one takes its place."""
        started = next((entry for entry in self.open_files.values() if entry.is_new_script), None)
        return not started or not started.edited or self.confirm(
            'Discard the new script that you started?', 'There can be only one new script at a time.')

    def find_replaced(self, entry):
        """Which step a copy takes the place of: the one that ran the original. None if there is none."""
        if not entry.copied or not self.timeline or entry.copied.group == 'linked':
            return None
        steps = self.timeline.draft.steps
        chosen = getattr(getattr(self.timeline, 'chart', None), 'key', None)
        if isinstance(chosen, int) and chosen < len(steps) and steps[chosen] == entry.copied.stage:
            return chosen
        return steps.index(entry.copied.stage) if entry.copied.stage in steps else None

    def save_new(self, add):
        entry, name = self.current, self.name.text().strip()
        if not name:
            self.give_up()
            self.name.setFocus()
            self.shell.notify('Give the new script a name first.', GOLD)
            return
        name += '' if name.endswith('.py') else '.py'
        source = self.make_source(entry)
        if source is None:
            self.give_up()
            return
        shared, copied, text = entry.file.group != OWN, entry.copied, entry.text
        together = copied and copied.prompt and copied.is_shared
        place = self.find_replaced(entry) if add else None

        def write():
            if together:
                original = script_files.read(self.home, copied)
                return script_files.duplicate(self.home, self.survey, copied, name, [
                    make_change(copied.name, original, source)] if source != original else [], **known)
            return script_files.create(self.home, self.survey, name, source, shared=shared, **known)

        known = self.known

        def saved(outcome):
            del self.open_files[entry.file.key]
            entry.copied = None
            entry.file = replace(entry.file, owner=name if shared else self.pipeline, name=name, exists=True)
            self.open_files[entry.file.key] = entry
            entry.keep(source)
            self.code.mark_saved(text)
            self.take_survey(outcome.survey)
            stage = entry.file.stage
            if add and self.timeline and self.shell.current is self:
                self.shell.back()  # The new step still has to be saved there.
            adding = add and bool(self.timeline) and stage not in self.timeline.draft.steps
            accepted = self.tell_timeline(outcome, stage, f'Saved {name}' + (
                ' · Save the pipeline to use the new step' if adding else ''), add=adding and place is None)
            if place is not None and accepted:
                self.timeline.replace(self.timeline.draft, place, stage)

        self.publish(write, saved, [entry])

    def tell_timeline(self, outcome, stage, message, *, add=False):
        """Pass a save on. Returns whether the timeline shows the saved files now."""
        document, accepted = outcome.survey.document, False
        self.shell.notify(message)
        if self.timeline:
            self.timeline.script_saved(self.timeline.draft, dict(stage=stage, doc=document, changed=outcome.changed), add)
            # It keeps its old document if the order was changed elsewhere, and says so.
            accepted = bool(document) and self.timeline.draft.doc['revision'] == document['revision']
        else:
            self.session.saved.emit()
        if not outcome.changed:
            self.shell.notify(message)
        return accepted

    def add_existing(self):
        stage = self.stage
        if not self.add_step.isEnabled() or not stage:
            return
        doc = self.timeline.draft.doc
        if not any(row['name'] == stage['name'] for row in doc[stage['type'] + 's']):
            self.shell.warn('The timeline does not know this script yet. Reload the pipeline first.')
            return
        self.shell.back()
        if self.shell.current is not self:
            self.timeline.accept(self.timeline.draft, stage)

    # Leaving -------------------------------------------------------------------------------------

    def close_file(self, discard=False):
        """:q goes back. After :wq the save has only just started, so that comes first."""
        if self.saving or self.waiting:
            self.leaving = True
        elif self.shell.current is self:
            if discard and self.current:
                self.current.text = self.current.saved
                self.code.mark_saved()
                self.name.clear()
            self.shell.back()

    def leave_if_asked(self):
        if self.leaving and self.shell.current is self:
            self.leaving = False
            self.shell.back()
