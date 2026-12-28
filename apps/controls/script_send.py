"""Ask before a sample goes to a provider. What is shown here is exactly what will be sent."""
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QPlainTextEdit, QScrollArea, QSizePolicy, QWidget

from .script_files import SERVICES
from .script_model import name_value
from .theme import Button, GOLD, box, caption, label, line, note, panel
from .ui import Page

HOSTS = {'openai': 'api.openai.com', 'anthropic': 'api.anthropic.com'}


def show_text(name, text, height):
    """Text to read. It takes the height that the page has left, but at least this, and scrolls inside."""
    field = QPlainTextEdit()
    field.setReadOnly(True)
    field.setPlainText(text)
    field.setAccessibleName(name)
    field.setTabChangesFocus(True)
    field.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Ignored)  # Qt's own wish would push the rest out of sight.
    field.setMinimumHeight(height)
    return field


def make_scroll(content):
    """A part of a page that scrolls by itself, so that what is around it stays in sight."""
    scroll = QScrollArea()
    scroll.setWidgetResizable(True)
    scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
    scroll.setFocusPolicy(Qt.NoFocus)
    scroll.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Ignored)
    scroll.setWidget(content)
    return scroll


class SendReview(Page):
    """One approval is for one request: this very object, which nothing can change any more."""
    title = 'Real test'
    width_hint = 860
    height_hint = 800
    hint = 'Nothing is sent before you choose Send.'

    def __init__(self, shell, request, approve):
        super().__init__(shell)
        self.request, self.approve = request, approve
        service = SERVICES[request.provider]
        self.body.setAlignment(Qt.Alignment())
        self.body.setSpacing(10)
        self.body.addWidget(label(f'Send this to {service}?', 22, weight=500))
        content = QWidget()
        column = box(content, vertical=True, gap=10)
        facts = panel(column, margin=12, gap=5)
        extra = ('Speed', request.tier) if request.provider == 'openai' else ('Thinking', request.thinking)
        for name, value in (
            ('To', f'{service}, at {HOSTS[request.provider]}'), ('Model', request.model),
            ('Settings', f'Effort: {name_value(request.effort)}   ·   {extra[0]}: {name_value(extra[1])}'),
            ('Paid with', f'Your {service} API key. {service} may charge for it.'),
        ):
            heading = caption(name)
            heading.setFixedWidth(92)
            facts.addLayout(line(heading, (label(value, 15, wrap=True), 1)))
        self.sample = show_text('Sample to send', request.sample, 60)
        self.prompt = show_text('Instructions to send', request.prompt, 96)
        for title, field, share in (('The sample, sent between <transcript> tags', self.sample, 1),
                                    ('The instructions', self.prompt, 3)):
            part = box(vertical=True, gap=5)
            part.addWidget(caption(title))
            part.addWidget(field, 1)
            column.addLayout(part, share)
        self.body.addWidget(make_scroll(content), 1)
        # Below what scrolls: the consequences and both answers are always in sight.
        self.body.addWidget(note('Nothing else is sent: no other file, no dictation and not the script, which does not '
                                 'run. The answer only appears under Try it.'))
        self.initial = self.decline = Button('Not now', shell.back)
        self.send = Button(f'Send to {service}', self._send, 'primary')
        self.body.addLayout(line((note('Once it is sent, stopping cannot take it back.', GOLD), 1), self.decline, self.send))

    def _send(self):
        self.send.setEnabled(False)  # A second click must not become a second request.
        self.shell.back()
        self.approve(self.request)
