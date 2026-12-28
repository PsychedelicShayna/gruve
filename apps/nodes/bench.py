"""Where a post-processor is run on words of yours, and where you use what came of them.

It runs in a process of its own, so nothing that a node does can stop the window. What is on screen is
what runs, saved or not. The nodes run as they are. Only what would leave, such as a line for a file or
a voice, waits here with a button of its own.
"""
import json
import os
from pathlib import Path
import sys
import threading

from PySide6.QtCore import QProcess, QProcessEnvironment, Qt, Signal
from PySide6.QtWidgets import (QApplication, QCheckBox, QFrame, QHBoxLayout, QLabel, QPlainTextEdit, QPushButton,
                               QScrollArea, QVBoxLayout, QWidget)

from ...shape.nodes.world import World
from . import look

PACKAGE = Path(__file__).resolve().parents[2] / 'core/python'


def name_act(kind, details):
    """What the button for an act says."""
    return {
        'append': f'Add to {details.get("file")}',
        'copy': 'Copy',
        'speak': 'Speak it',
        'show': 'Show it',
    }.get(kind, kind.capitalize())


class Entry(QFrame):
    """One thing that came of the words: what it is, the text, and what can be done with it."""

    def __init__(self, title, text, tone=look.MUTED, button=None, size=14):
        super().__init__()
        box = QVBoxLayout(self)
        box.setContentsMargins(0, 0, 0, 0)
        box.setSpacing(2)
        head = QHBoxLayout()
        head.setSpacing(10)
        name = QLabel(title)
        name.setStyleSheet(f'color: {tone}; font-size: 13px')
        head.addWidget(name)
        if button:
            head.addWidget(button)
        head.addStretch(1)
        box.addLayout(head)
        if text:
            words = QLabel(text, wordWrap=True, textFormat=Qt.PlainText)
            words.setTextInteractionFlags(Qt.TextSelectableByMouse)
            words.setFont(look.sans(size))
            words.setStyleSheet(f'font-size: {size}px')
            box.addWidget(words)


class Bench(QWidget):
    began = Signal(str)       # The words that go in.
    happened = Signal(dict)
    ended = Signal(dict)      # The last event, or {} if it was stopped.
    done = Signal(str)        # Where the node stands whose act was carried out.
    answered = Signal(object, str)  # From another thread: the button of an act, and what went wrong.

    def __init__(self, parent=None):
        super().__init__(parent, objectName='bench')
        self.process, self.rest, self.last = None, b'', {}
        self.acts, self.problems, self.has_unasked, self.detail = [], [], False, None
        self.command, self.home = None, Path()
        box = QHBoxLayout(self)
        box.setContentsMargins(14, 10, 14, 12)
        box.setSpacing(20)
        left = QVBoxLayout()
        left.setSpacing(6)
        title = QLabel('What you say')
        title.setFont(look.sans(14, 600))
        left.addWidget(title)
        self.words = QPlainTextEdit(objectName='say')
        self.words.setAccessibleName('What you say')
        self.words.setPlaceholderText('Write or paste some words here, as you would dictate them')
        self.words.setTabChangesFocus(True)
        self.words.installEventFilter(self)
        left.addWidget(self.words, 1)
        row = QHBoxLayout()
        row.setSpacing(12)
        self.go = QPushButton('Run', objectName='go')
        self.go.setToolTip('Ctrl+Enter')
        self.go.clicked.connect(self.toggle)
        self.asks = QCheckBox('Ask models')
        self.asks.setToolTip('Send your words to the models in the graph, with the keys that GRUVE keeps.\n'
                             'Without it they pass by a model unchanged, and a decision is its first option')
        row.addWidget(self.go)
        row.addWidget(self.asks)
        row.addStretch(1)
        left.addLayout(row)
        box.addLayout(left, 4)
        right = QVBoxLayout()
        right.setSpacing(6)
        self.title = QLabel('What comes of it')
        self.title.setFont(look.sans(14, 600))
        right.addWidget(self.title)
        self.area = QScrollArea(widgetResizable=True)
        self.area.setAccessibleName('What comes of it')
        self.area.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        right.addWidget(self.area, 1)
        box.addLayout(right, 6)
        self.answered.connect(self._finish_act)
        self.show_nothing()

    @property
    def is_running(self):
        return self.process is not None

    def toggle(self):
        self.stop() if self.is_running else self.start()

    # Running ------------------------------------------------------------------------------------

    def show_nothing(self):
        self.acts, self.problems, self.last, self.has_unasked, self.detail = [], [], {}, False, None
        self._show()

    def start(self):
        """`command` gives the file, the node, the folder, and what is not saved yet."""
        self.stop()
        asked = self.command() if self.command else None
        if not asked:
            return
        self.show_nothing()
        self.home, self.rest = asked['home'], b''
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
        process.start(sys.executable, ['-m', 'gruve.shape.nodes.run', f'{asked["path"]}:{asked["name"]}',
                                       '--home', str(asked['home']), '--events'])
        said = self.words.toPlainText()
        process.write((json.dumps(
            {'said': said, 'asks': self.asks.isChecked(), 'drafts': asked['drafts']}) + '\n').encode())
        process.closeWriteChannel()
        self.process = process
        self.go.setText('Stop')
        self.began.emit(said)
        self._show()

    def stop(self):
        if self.process:
            process, self.process = self.process, None
            process.blockSignals(True)
            process.terminate()  # It ends the programs that its nodes started, too.
            if not process.waitForFinished(1000):
                process.kill()
                process.waitForFinished(500)
            process.deleteLater()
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
            self.acts.append(event)
        elif what in ('failed', 'broken'):
            self.problems.append((event['at'] or 'It cannot run', event['text']))
        elif what == 'unwired':
            self.problems.append((event['at'], f'waits for a wire at {event["text"]}'))
        elif what == 'made' and event.get('facts', {}).get('not_asked'):
            self.has_unasked = True
        if what in ('over', 'broken'):
            self.last = event
        self.happened.emit(event)

    def _finish(self, process):
        if process is not self.process:
            return process.deleteLater()
        self._read(process)
        self.process = None
        if not self.last:
            said = bytes(process.readAllStandardError()).decode(errors='replace').strip().splitlines()
            self.problems.append(('It ended by itself', said[-1] if said else 'It did not say why'))
        process.deleteLater()
        self._end(self.last)
        return None

    def _end(self, last):
        self.go.setText('Run')
        self._show()
        self.ended.emit(last)

    # What came of it ----------------------------------------------------------------------------

    def show_detail(self, detail):
        """More about one node: (title, text, {option: how well it fits}), or None."""
        if detail != self.detail:
            self.detail = detail
            self._show()

    def _show(self):
        self.title.setText('Running…' if self.is_running else 'What came of it' if self.last else 'What comes of it')
        page = QWidget()
        box = QVBoxLayout(page)
        box.setContentsMargins(0, 0, 8, 0)
        box.setSpacing(12)
        if self.detail:
            title, text, scores = self.detail
            box.addWidget(Entry(title, text, look.SKY))
            if scores:
                best = max(scores.values())
                for name, value in scores.items():
                    line = QLabel(f'{"▇" * max(1, round(14 * value))}  {name}  {value:.2f}')
                    line.setStyleSheet(f'color: {look.MINT if value == best else look.MUTED}; font-size: 12px')
                    box.addWidget(line)
        if self.last.get('words'):
            copy = QPushButton('Copy')
            copy.clicked.connect(lambda: (QApplication.clipboard().setText(self.last['words']), copy.setText('Copied')))
            box.addWidget(Entry('For your window', self.last['words'], look.MINT, copy, 16))
        for event in self.acts:
            if event['act'] != 'paste':
                box.addWidget(self._show_act(event))
        for at, text in self.problems:
            box.addWidget(Entry(at, text, look.RED))
        if self.has_unasked:
            ask = QPushButton('Ask them')
            ask.setToolTip(self.asks.toolTip())
            ask.clicked.connect(lambda: (self.asks.setChecked(True), self.start()))
            box.addWidget(Entry('No model was asked, so the words passed by them unchanged', '', look.GOLD, ask))
        if not box.count():
            box.addWidget(Entry(
                '' if self.is_running else 'Nothing came of these words' if self.last else 'Ctrl+Enter runs it. What '
                'would leave the graph, such as a line for a file, waits here for your click.', '', look.FAINT))
        box.addStretch(1)
        self.area.setWidget(page)

    def _show_act(self, event):
        name = name_act(event['act'], event['details'])
        button = QPushButton(event.get('done') or name, enabled=not event.get('done'))
        button.clicked.connect(lambda: self.carry_out(event, button))
        return Entry('Waits for you', event['text'], look.MINT, button)

    def carry_out(self, event, button):
        """Do what a node would do. Some of it takes long, such as speaking, so it gets a thread."""
        if event['act'] == 'copy':
            QApplication.clipboard().setText(event['text'])
            return self._finish_act((event, button), '')
        button.setEnabled(False)

        def work():
            try:
                World(self.home).act(event['act'], event['text'], **event['details'])
            except Exception as problem:
                self.answered.emit((event, button), str(problem) or type(problem).__name__)
            else:
                self.answered.emit((event, button), '')

        threading.Thread(target=work, daemon=True).start()
        return None

    def _finish_act(self, of, problem):
        event, _ = of
        if event not in self.acts:
            return  # Another run began in the meantime.
        if problem:
            self.problems.append((name_act(event['act'], event['details']), problem))
        else:
            event['done'] = 'Done'
            self.done.emit(event['at'])
        self._show()

    def eventFilter(self, watched, event):
        if event.type() == event.Type.KeyPress and event.key() in (Qt.Key_Return, Qt.Key_Enter) and (
                event.modifiers() & Qt.ControlModifier):
            self.start()
            return True
        return False
