"""Where a post-processor is tried: words go in, and what became of them is listed.

It runs in a process of its own, so nothing that a node does can stop the window. What is on screen is
what runs, saved or not.
"""
import json
import os
from pathlib import Path
import sys

from PySide6.QtCore import QProcess, QProcessEnvironment, Qt, QTimer, Signal
from PySide6.QtWidgets import (QApplication, QHBoxLayout, QLabel, QMenu, QPlainTextEdit, QPushButton, QToolButton,
                               QTextBrowser, QVBoxLayout, QWidget)
from html import escape

from . import look

PACKAGE = Path(__file__).resolve().parents[2] / 'core/python'
SAMPLES = {
    'A short remark': 'um so the the build is green again',
    'A longer thought': 'so um I was thinking that that we should move the jason parser out of the hot path because '
    'uh right now every request parses the whole thing twice and and nobody notices until the cash is cold '
    'which is you know exactly when it hurts the most',
    'A note to self': 'note to self buy more coffee before the the guests come',
    'Several ideas': 'first we fix the login page. then um we look at the logs again\nafter that the release notes\n'
    'and finally we we tell everyone',
}


class Bench(QWidget):
    began = Signal(str)       # The words that go in.
    happened = Signal(dict)
    ended = Signal(dict)      # The last event, or {} if it was stopped.
    real_wanted = Signal()

    def __init__(self, parent=None):
        super().__init__(parent, objectName='bench')
        self.process, self.rest, self.lines, self.last = None, b'', [], {}
        self.is_real = False
        box = QHBoxLayout(self)
        box.setContentsMargins(14, 10, 14, 12)
        box.setSpacing(16)
        left = QVBoxLayout()
        left.setSpacing(6)
        head = QHBoxLayout()
        title = QLabel('What you say')
        title.setFont(look.sans(14, 600))
        samples = QToolButton(text='Samples ▾', objectName='quiet', popupMode=QToolButton.InstantPopup)
        menu = QMenu(samples)
        for name, words in SAMPLES.items():
            menu.addAction(name, lambda words=words: self.say(words))
        samples.setMenu(menu)
        head.addWidget(title, 1)
        head.addWidget(samples)
        left.addLayout(head)
        self.words = QPlainTextEdit(objectName='say')
        self.words.setPlainText(SAMPLES['A longer thought'])
        self.words.setAccessibleName('What you say')
        self.words.setPlaceholderText('Write what you would say')
        self.words.setTabChangesFocus(True)
        self.words.installEventFilter(self)
        left.addWidget(self.words, 1)
        row = QHBoxLayout()
        self.go = QPushButton('Rehearse', objectName='go')
        self.go.setToolTip(
            'Try it. Nothing is pasted, written or sent, and stand-ins answer for the models.  Ctrl+Enter'
        )
        self.go.clicked.connect(self.toggle)
        self.live = QPushButton('After each change', checkable=True)
        self.live.setToolTip('Rehearse again whenever something was changed')
        self.real = QPushButton('For real…', objectName='quiet')
        self.real.setToolTip('Do it: paste, write and ask models. You see first what that will be')
        self.real.clicked.connect(self.real_wanted)
        for button in self.go, self.live, self.real:
            row.addWidget(button)
        row.addStretch(1)
        left.addLayout(row)
        box.addLayout(left, 5)
        right = QVBoxLayout()
        right.setSpacing(6)
        head = QHBoxLayout()
        self.title = QLabel('What becomes of it')
        self.title.setFont(look.sans(14, 600))
        self.copy = QToolButton(text='Copy', objectName='quiet')
        self.copy.setToolTip('Copy the text that came out')
        self.copy.clicked.connect(self._copy)
        head.addWidget(self.title, 1)
        head.addWidget(self.copy)
        right.addLayout(head)
        self.result = QTextBrowser()
        self.result.setAccessibleName('What becomes of it')
        self.result.setOpenLinks(False)
        right.addWidget(self.result, 1)
        box.addLayout(right, 6)
        self.again = QTimer(self, singleShot=True, interval=350)
        self.command = None
        self.show_nothing()

    def show_nothing(self):
        self.lines, self.last, self.texts = [], {}, []
        self.copy.hide()
        self.title.setText('What becomes of it')
        self.result.setHtml(
            f'<p style="color:{look.FAINT}">Ctrl+Enter rehearses it. Nothing is pasted, written or sent.</p>'
        )

    def say(self, words):
        self.words.setPlainText(words)
        self.words.setFocus()

    @property
    def is_running(self):
        return self.process is not None

    def toggle(self):
        self.stop() if self.is_running else self.start()

    def start(self, for_real=False):
        """`command` gives the file, the node, the folder, the drafts and what nodes pretend."""
        self.stop()
        asked = self.command() if self.command else None
        if not asked:
            return
        self.is_real, self.lines, self.texts, self.last, self.rest = for_real, [], [], {}, b''
        process = QProcess(self)
        environment = QProcessEnvironment.systemEnvironment()
        environment.insert(
            'PYTHONPATH', os.pathsep.join(filter(None, [str(PACKAGE), os.environ.get('PYTHONPATH', '')]))
        )
        environment.insert('PYTHONDONTWRITEBYTECODE', '1')
        process.setProcessEnvironment(environment)
        process.setWorkingDirectory(str(asked['home']))
        process.readyReadStandardOutput.connect(lambda: self._read(process))
        process.finished.connect(lambda *_: self._finish(process))
        process.start(sys.executable, ['-m', 'gruve.shape.nodes.run', f'{asked["path"]}:{asked["name"]}', '--home',
                                       str(asked['home']), '--events', *(['--for-real'] if for_real else [])])
        said = self.words.toPlainText()
        process.write(
            (json.dumps({'said': said, 'pretend': asked['pretend'], 'drafts': asked['drafts']}) + '\n').encode()
        )
        process.closeWriteChannel()
        self.process = process
        self.go.setText('Stop')
        self.began.emit(said)
        self._show()

    def stop(self):
        if self.process:
            process, self.process = self.process, None
            process.blockSignals(True)
            process.kill()
            process.finished.connect(process.deleteLater)
            process.waitForFinished(500)
            self._end({})

    def _read(self, process):
        if process is not self.process:
            return
        *lines, self.rest = (self.rest + bytes(process.readAllStandardOutput())).split(b'\n')
        for line in lines:
            self._take(json.loads(line))
        if lines:
            self._show()

    def _take(self, event):
        what = event['is']
        if what == 'act':
            details = (
                f'to {event["file"]}' if event.get('file') else f'with {event["keys"]}' if event.get('keys') else ''
            )
            verb = event['act'] if self.is_real else f'would {event["act"]}'
            self.lines.append((look.MINT, f'{verb} {details}'.strip(), event['text'], event['t']))
            self.texts.append(event['text'])
        elif what in ('failed', 'broken'):
            self.lines.append((look.RED, event['at'] or 'It cannot run', event['text'], event.get('t', 0)))
        elif what == 'unwired':
            self.lines.append((look.GOLD, event['at'], event['text'], event.get('t', 0)))
        if what in ('over', 'broken'):
            self.last = event
            for pin, values in event.get('values', {}).items():
                for value in values:
                    self.lines.append((look.SKY, f'comes out {pin}'.strip(), value, None))
                    self.texts.append(value)
        self.happened.emit(event)

    def _finish(self, process):
        if process is not self.process:
            return process.deleteLater()
        self._read(process)
        self.process = None
        if not self.last:
            said = bytes(process.readAllStandardError()).decode(errors='replace').strip().splitlines()
            self.lines.append((look.RED, 'It ended by itself', said[-1] if said else 'It did not say why', None))
        process.deleteLater()
        self._end(self.last)
        return None

    def _end(self, last):
        self.go.setText('Rehearse')
        if last.get('lost'):
            self.lines.append((look.GOLD, 'The words went nowhere', 'GRUVE keeps them in the history then.', None))
        self._show()
        self.ended.emit(last)

    def _show(self):
        self.title.setText(('Doing it…' if self.is_real else 'Rehearsing…') if self.is_running else 'What became of it')
        self.copy.setVisible(bool(self.texts))
        rows = []
        for tone, what, text, at in self.lines:
            time = f' <span style="color:{look.FAINT}">after {at:.1f} s</span>' if at is not None and at >= .05 else ''
            rows.append(f'<p style="margin:0 0 9px 0"><span style="color:{tone}">{escape(what)}</span>{time}<br>'
                        f'{escape(text).replace(chr(10), "<br>")}</p>')
        if not rows:
            rows.append(f'<p style="color:{look.FAINT}">{"…" if self.is_running else "Nothing."}</p>')
        self.result.setHtml(''.join(rows))
        self.result.verticalScrollBar().setValue(self.result.verticalScrollBar().maximum())

    def _copy(self):
        QApplication.clipboard().setText('\n'.join(self.texts[-1:]))

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress and event.key() in (Qt.Key_Return, Qt.Key_Enter) and (
                event.modifiers() & Qt.ControlModifier):
            self.start()
            return True
        return False
