"""The model settings of a script that GRUVE recognizes, as a form instead of code."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QGridLayout, QWidget

from .script_files import SERVICES
from .theme import Button, Choice, GOLD, MUTED, box, caption, label, line, note

# Suggestions only. Any other name can be typed, and only a real test shows whether a key may use it.
MODELS = {
    'openai': ('gpt-6-luna', 'gpt-6.1-terra', 'gpt-6.3-astra'),
    'anthropic': ('claude-haiku-5-5', 'claude-sonnet-5-6', 'claude-opus-5-6', 'claude-fable-5-2'),
}
EFFORTS = {
    'openai': ('none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'),
    'anthropic': ('low', 'medium', 'high', 'xhigh', 'max'),
}
NAMES = {'xhigh': 'Extra high', 'max': 'Maximum', 'disabled': 'Off', 'none': 'None'}
TIERS = ('priority', 'default', 'flex', 'auto', 'scale')
THINKING = ('disabled', 'adaptive')


def name_value(value):
    return NAMES.get(value, value.capitalize())


class ModelForm(QWidget):
    """Shows the settings that a script has, and asks for others. The page changes the script."""
    chosen = Signal(dict)
    prompt_wanted = Signal()

    def __init__(self):
        super().__init__()
        self.details = {}
        self.service = label('', 15, weight=500)
        self.model, self.effort, self.speed = Choice('Model'), Choice('Effort'), Choice('Speed')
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
        self.model.blockSignals(True)
        self.model.clear()
        self.model.addItems(list(dict.fromkeys((details['model'], *MODELS[provider]))))
        self.model.setCurrentIndex(0)
        self.model.blockSignals(False)
        self.effort.fill([(name_value(value), value) for value in EFFORTS[provider]], details['effort'])
        key = self.speed_key
        self.speed_name.setText('SPEED' if key == 'tier' else 'THINKING')
        self.speed.setAccessibleName('Speed' if key == 'tier' else 'Thinking')
        self.speed.fill([(name_value(value), value) for value in (TIERS if key == 'tier' else THINKING)], details[key])
        variables = sorted(details.get('overrides', {}).values())
        self.tell(f'{" and ".join(variables)} can still change this. A choice here ends that.' if variables else
                  f'Uses your {SERVICES[provider]} key each time it runs.')
        self.prompt.setText(f'Edit {prompt}' if prompt else 'Edit the prompt')
        self.prompt.setVisible(bool(prompt))

    def tell(self, text, *, problem=False):
        self.told.setText(text)
        self.told.setStyleSheet(f'background:transparent; color:{GOLD if problem else MUTED}')

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):  # Otherwise the window would take it.
            event.accept()
        else:
            super().keyPressEvent(event)
