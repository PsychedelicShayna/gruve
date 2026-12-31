"""Try the script on typed text: in an offline sandbox, or with its real model once that is approved."""
from threading import Event

from PySide6.QtCore import QSize
from PySide6.QtWidgets import QPlainTextEdit

from . import script_files
from .gallery import plain
from .script_files import SERVICES
from .script_send import SendReview
from .theme import Button, GOLD, MINT, MUTED, caption, line, note, panel
from ..filter_studio import trials

SAFE = 'Offline sandbox. No network access. Your files are unchanged.'


class Field(QPlainTextEdit):
    """A small text field. Qt's own would like to be far taller, and push the result out of sight."""

    def __init__(self, name, hint, rows):
        super().__init__()
        self.rows = rows
        self.setAccessibleName(name)
        self.setPlaceholderText(hint)
        self.setTabChangesFocus(True)
        self.setMinimumHeight(self.sizeHint().height())

    def sizeHint(self):
        return QSize(180, self.rows * self.fontMetrics().lineSpacing() + 24)


class Sample:
    def __init__(self, page, layout):
        self.page = page
        self.running = None      # Set it to stop what runs now.
        self.finished = None     # Set once that has really ended.
        self.sending = self.outdated = False
        self.provider = None
        group = panel(layout, margin=13, gap=8)
        self.input = Field('Sample', 'Some text to try it on…', 2)
        self.output = Field('Result', 'What comes out appears here', 3)
        self.input.setPlainText('  Send my notes to the blue folder.  ')
        self.output.setReadOnly(True)
        self.button = Button('Try offline   F5', self.run)
        self.real = Button('', self.ask)
        self.status = note(SAFE)
        group.addLayout(line(caption('Try it'), None, self.button))
        group.addWidget(self.input, 1)
        group.addWidget(self.status)
        group.addWidget(self.output, 4)
        group.addWidget(self.real)
        self.real.hide()
        self.input.textChanged.connect(self.reset)

    def offer(self, provider):
        """Offer a real test when the script calls a provider that GRUVE knows, or None."""
        self.provider = provider
        self.real.setVisible(bool(provider))
        if provider:
            self.real.setText(f'Test with {SERVICES[provider]}…')
            self.real.setAccessibleName(f'Test with {SERVICES[provider]}. You see first what is sent')

    def say(self, text, color=MUTED):
        self.status.setStyleSheet(f'background:transparent; color:{color}')
        self.status.setText(text)

    def reset(self):
        """The script or the sample is another one now, so what is shown no longer belongs to it."""
        if self.sending:  # That was paid for. Show it, and say what it belongs to.
            self.outdated = True
            return
        self.stop()
        self.output.clear()
        self.say(SAFE)

    def stop(self):
        if self.running:
            self.running.set()

    def close(self):
        self.stop()
        if self.finished:
            self.finished.wait(.35)

    def fail(self, message):
        self.say('That did not work.', GOLD)
        self.output.setPlainText(message)

    def _work(self, task, done, *, says):
        """Do something that can be stopped, away from the window."""
        self.running = cancelled = Event()
        self.finished = finished = Event()
        self.button.setText('Stop')
        self.real.setEnabled(False)
        self.output.clear()
        self.say(says)

        def execute():
            try:
                return task(cancelled)
            finally:
                finished.set()

        def succeed(result):
            if cancelled.is_set():
                self.say('Stopped')
            else:
                done(result)

        def fail(message):
            if cancelled.is_set():
                self.say('Stopped. What was sent already cannot be taken back.' if self.sending else 'Stopped')
            else:
                self.fail(message)

        def finish():
            self.running, self.sending = None, False
            self.button.setText('Try offline   F5')
            self.real.setEnabled(True)

        self.page.run(execute, succeed, failed=fail, finally_=finish)

    # Offline ---------------------------------------------------------------------------------

    def run(self):
        if self.running:
            self.stop()
        else:
            self.page.prepare_trial(self._try)

    def _try(self, file, changes):
        text = plain(self.input)
        self._work(lambda cancelled: script_files.attempt(self.page.home, file, changes, text, cancelled),
                   self._show_result, says='Running…')

    def _show_result(self, result):
        if result['outcome'] == 'ok':
            self.output.setPlainText(result['output'])
            omitted = result.get('omitted')
            self.say(f'Done in {result["ms"]} ms.' + (f' Without {", ".join(omitted)}.' if omitted else ''), MINT)
        elif result['outcome'] == 'skipped':
            self.say(f'It did not run. {result["reason"]}. Nothing was sent.', GOLD)
        elif result['reason'] == 'No text returned':
            self.say('No text came out. A dictation would keep your original words.', GOLD)
        else:
            self.say('The script failed. A dictation would keep your original words.', GOLD)
            self.output.setPlainText(result['reason'])

    # With the model ----------------------------------------------------------------------------

    def ask(self):
        """Put together what would be sent and show all of it. Only a choice there sends it."""
        if not self.running:
            self.page.prepare_request(plain(self.input), lambda request: self.page.shell.open(
                SendReview, request, self._send))

    def _send(self, request):
        if self.running or self.page.departed:
            return
        self.sending, self.outdated = True, False
        service = SERVICES[request.provider]

        def show(answer):
            self.output.setPlainText(answer)
            self.say(f'{request.model} answered.' + (' You have changed the text since.' if self.outdated else ''), MINT)

        self._work(lambda cancelled: trials.send(request, approved=True, cancelled=cancelled), show,
                   says=f'Waiting for {service}…')
