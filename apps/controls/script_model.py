"""The model settings of a script that GRUVE recognizes, as a form instead of code."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QGridLayout, QWidget

from ...post import catalog
from ...shape.filters import source_files
from .model_list import Lister, describe, efforts, thinking
from .script_files import SERVICES
from .theme import Button, Choice, GOLD, MUTED, box, caption, label, line, note

NAMES = {'xhigh': 'Extra high', 'max': 'Maximum', 'disabled': 'Off', 'none': 'None'}
TIERS = ('priority', 'default', 'flex', 'auto', 'scale')


def name_value(value):
    return NAMES.get(value, value.capitalize())


class Names(Choice):
    """The model field. It says when its list is opened."""
    opened = Signal()

    def showPopup(self):
        self.opened.emit()
        super().showPopup()


class ModelForm(QWidget):
    """Shows the settings that a script has, and asks for others. The page changes the script."""
    chosen = Signal(dict)
    prompt_wanted = Signal()

    def __init__(self):
        super().__init__()
        self.details, self.entries = {}, []
        # Showing a script reads the saved list only. Opening the model list asks the provider for a fresh one.
        self.lister = Lister(self)
        self.lister.listed.connect(self.show_list)
        self.service = label('', 15, weight=500)
        self.model, self.effort, self.speed = Names('Model'), Choice('Effort'), Choice('Speed')
        self.model.opened.connect(lambda: self.details and self.lister.ask(self.details['provider']))
        self.model.setEditable(True)
        self.model.setInsertPolicy(Choice.NoInsert)
        self.speed_name = caption('Speed')
        self.told = note()
        self.prompt = Button('Edit the prompt', self.prompt_wanted.emit)

        column = box(self, vertical=True, gap=8)
        column.addLayout(line(caption('Rewrite with a model'), None, self.service))
        fields = QGridLayout()
        fields.setHorizontalSpacing(8)
        fields.setVerticalSpacing(4)
        fields.addWidget(caption('Model'), 0, 0, 1, 2)
        fields.addWidget(self.model, 1, 0, 1, 2)
        fields.addWidget(caption('Effort'), 2, 0)
        fields.addWidget(self.speed_name, 2, 1)
        fields.addWidget(self.effort, 3, 0)
        fields.addWidget(self.speed, 3, 1)
        column.addLayout(fields)
        column.addWidget(self.told)
        column.addWidget(self.prompt)

        self.model.activated.connect(lambda _: self._choose_model())
        self.model.lineEdit().editingFinished.connect(self._choose_model)
        self.effort.activated.connect(lambda _: self._choose('effort', self.effort.currentData()))
        self.speed.activated.connect(lambda _: self._choose(self.speed_key, self.speed.currentData()))

    @property
    def speed_key(self):
        return 'tier' if self.details.get('provider') == 'openai' else 'thinking'

    def _choose(self, setting, value):
        overrides = self.details.get('overrides', {})
        if value and (value != self.details.get(setting) or setting in overrides):
            # Qt tells twice about a typed name that is in the list, and that must stay one change.
            self.details = {**self.details, setting: value,
                            'overrides': {key: name for key, name in overrides.items() if key != setting}}
            self.chosen.emit({setting: value})

    def _choose_model(self):
        self._choose('model', self.model.currentText().strip())

    def show_details(self, details, *, prompt=''):
        """Fill in what the script says. `details` is that of source_files.model_info."""
        self.details, provider = details, details['provider']
        self.service.setText(SERVICES[provider])
        self.list_models(details['model'])
        variables = sorted(details.get('overrides', {}).values())
        self.tell(f'{" and ".join(variables)} can still change this. A choice here ends that.' if variables else
                  f'Uses your {SERVICES[provider]} key each time it runs.')
        self.prompt.setText(f'Edit {prompt}' if prompt else 'Edit the prompt')
        self.prompt.setVisible(bool(prompt))

    def list_models(self, text):
        """Offer the provider's saved list and what this script's model supports. Keep `text` in the field."""
        details, provider = self.details, self.details['provider']
        # The older cleanup script takes only names of this form.
        self.entries = [entry for entry in catalog.models(provider) if source_files._model_id(provider, entry.id)]
        self.model.blockSignals(True)
        self.model.clear()
        self.model.addItems(list(dict.fromkeys((details['model'], *(entry.id for entry in self.entries)))))
        self.model.setCurrentIndex(self.model.findText(text, Qt.MatchExactly | Qt.MatchCaseSensitive))
        self.model.setEditText(text)
        self.model.blockSignals(False)
        entry = catalog.match(self.entries, details['model'])
        key = self.speed_key
        # What the script says is always shown, also when the model does not support it.
        levels = list(dict.fromkeys((*(efforts(entry) or efforts(None)), details['effort'])))
        speeds = TIERS if key == 'tier' else list(dict.fromkeys((*(thinking(entry) or thinking(None)), details[key])))
        self.effort.fill([(name_value(value), value) for value in levels], details['effort'])
        self.speed_name.setText('SPEED' if key == 'tier' else 'THINKING')
        self.speed.setAccessibleName('Speed' if key == 'tier' else 'Thinking')
        self.speed.fill([(name_value(value), value) for value in speeds], details[key])

    def show_list(self, provider, reason, advice):
        """A fresh list arrived, or could not. A name being typed stays."""
        if provider != self.details.get('provider'):
            return
        opened = self.model.view().isVisible()
        if opened:
            self.model.hidePopup()
        self.list_models(self.model.currentText())
        if opened:
            Choice.showPopup(self.model)
        if reason and not self.entries:
            self.tell(describe(provider, 0, reason=reason, advice=advice))

    def tell(self, text, *, problem=False):
        self.told.setText(text)
        self.told.setStyleSheet(f'background:transparent; color:{GOLD if problem else MUTED}')

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):  # Otherwise the window would take it.
            event.accept()
        else:
            super().keyPressEvent(event)
