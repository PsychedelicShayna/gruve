"""Try a post-processor on any text: what goes in on the left, what it pastes on the right.

Under them every node is listed by the name it is bound to, with the envelope it gave, as the
source would read with its values filled in.

A run is a test unless "For real" is on. In a test models are stand-ins, and paste, log, notify and
command are only written down. For real, models are asked and programs run. What is pasted is
shown here either way and goes nowhere else: the editor never pastes into another window.
"""
import html
import io
import threading

from PySide6.QtCore import QObject, Signal
from PySide6.QtWidgets import QCheckBox, QHBoxLayout, QLabel, QPlainTextEdit, QPushButton, QTextBrowser, QVBoxLayout, QWidget

from ...shape.post.envelope import Just
from ...shape.post.running import run
from ...shape.post.world import Live, Rehearsal
from . import theme

IDLE = 'Type or paste any text, then run it.'
DID = {'paste': 'pasted', 'log': 'logged', 'notify': 'notified', 'command': 'ran'}


class Runner(QObject):
    """Runs a graph in a thread of its own and hands every event to the window's thread."""
    happened = Signal(object)
    finished = Signal(object, object)

    def __init__(self):
        super().__init__()
        self._stop = threading.Event()
        self.running = False

    def start(self, graph, text, real, answers):
        self._stop = stop = threading.Event()
        self.running = True
        world = Live(io.StringIO()) if real else Rehearsal(speed=0.2, answers=answers)

        def work():
            take = run(graph, Just(text), world, report=self.happened.emit, stopped=stop.is_set, limit=120)
            self.finished.emit(take, world)
        threading.Thread(target=work, daemon=True, name='post:try').start()

    def stop(self):
        self._stop.set()


def _caption(text):
    label = QLabel(text)
    label.setObjectName('caption')
    label.setFont(theme.font(11, 600))
    return label


class Trying(QWidget):
    picked = Signal(str)      # The name of a node clicked in the list.
    started = Signal()
    event = Signal(object)
    done = Signal(object)
    asked = Signal()            # A run is wanted, and has not started.

    def __init__(self):
        super().__init__()
        self.setObjectName('trying')
        self.runner = Runner()
        self.runner.happened.connect(self._happened)
        self.runner.finished.connect(self._finished)
        self.answers = {}   # Name of a judge or score node -> the answer it gives in a test.
        self.order, self.values, self.effects, self.heard = [], {}, [], None

        self.said = QPlainTextEdit()
        self.said.setFont(theme.font(14))
        self.said.setPlaceholderText('What was said. Type or paste any text.')
        self.said.setTabChangesFocus(True)
        self.pasted = QPlainTextEdit()
        self.pasted.setFont(theme.font(14))
        self.pasted.setReadOnly(True)
        self.pasted.setPlaceholderText('What it pastes shows here.')
        self.go = QPushButton('Run  F5')
        self.go.setObjectName('primary')
        self.go.clicked.connect(self.toggle)
        self.real = QCheckBox('For real')
        self.real.setFont(theme.font(12))
        self.real.setToolTip('Your Python and through() run in either mode. Use trusted files only.\n'
                             'Off simulates built-in models, logging, notifications and commands.\n'
                             'On runs effects. Text generation needs the GRUVE dictation client.\n'
                             'Paste output stays in this editor.')
        self.status = QLabel(IDLE)
        self.status.setObjectName('muted')
        self.status.setFont(theme.font(12))
        self.out_caption = _caption('WOULD PASTE')
        self.real.toggled.connect(lambda on: self._render())
        self.trace = QTextBrowser()
        self.trace.setOpenLinks(False)
        self.trace.setLineWrapMode(QTextBrowser.NoWrap)   # One name on one line, like the source.
        self.trace.setFont(theme.mono(12))
        self.trace.anchorClicked.connect(lambda url: self.picked.emit(url.path()))
        self.trace.setPlaceholderText('After a run every name of the graph is listed here with the envelope its node gave.')

        head = QHBoxLayout()
        head.setSpacing(10)
        head.addWidget(_caption('TRY'))
        head.addWidget(self.status, 1)
        head.addWidget(self.real)
        head.addWidget(self.go)
        texts = QHBoxLayout()
        texts.setSpacing(10)
        for caption, box in ((_caption('SAID'), self.said), (self.out_caption, self.pasted)):
            column = QVBoxLayout()
            column.setSpacing(4)
            column.addWidget(caption)
            column.addWidget(box)
            texts.addLayout(column, 1)
        layout = QVBoxLayout(self)
        layout.setContentsMargins(12, 8, 12, 10)
        layout.setSpacing(8)
        layout.addLayout(head)
        layout.addLayout(texts, 2)
        layout.addWidget(self.trace, 3)
        self.graph = None

    def set_graph(self, graph, order):
        self.graph, self.order = graph, order
        self.go.setEnabled(graph is not None)

    def kept(self):
        """What the list shows now, to show again when its graph is opened again."""
        return self.heard, dict(self.values), list(self.effects), self.status.text()

    def kept_from(self, take, status):
        """The same for a run that was not made here, such as the run of a post-processor inside another."""
        values = {name: (step.state, next((o for o in step.outputs if o.is_just), step.outputs[-1] if step.outputs else None))
                  for name, step in take.steps.items()}
        return take.heard, values, [], status

    def show_kept(self, kept=None):
        """Show a run again, or nothing if the graph on the canvas has not run as it is."""
        if self.runner.running:
            return
        self.heard, values, effects, status = kept or (None, {}, [], IDLE)
        self.values, self.effects = dict(values), list(effects)
        self.status.setText(status)
        self._render()

    def toggle(self):
        if self.runner.running:
            self.runner.stop()
        else:
            self.start()   # Also with no graph: what was just typed may have put the source right.

    def start(self):
        self.asked.emit()   # The window takes what was just typed, so that the run is of the source as it shows.
        if self.runner.running or self.graph is None:
            return
        self.values, self.effects, self.heard = {}, [], None
        self.go.setText('Stop')
        self.status.setText('Running…')
        self.started.emit()
        self.runner.start(self.graph, self.said.toPlainText(), self.real.isChecked(), dict(self.answers))

    def _happened(self, event):
        if not event.path:
            if event.kind == 'heard':
                self.heard = event.envelope
            elif event.kind == 'start':
                self.values.setdefault(event.name, ('running', None))
            elif event.kind == 'done':
                had = self.values.get(event.name, (None, None))[1]
                keep = had if had is not None and had.is_just and not event.envelope.is_just else event.envelope
                self.values[event.name] = ('failed' if event.envelope.failed else 'done' if keep.is_just else 'nothing', keep)
            elif event.kind in ('skip', 'cancel'):
                self.values[event.name] = ('skipped' if event.kind == 'skip' else 'cancelled', None)
        if event.kind == 'effect':
            self.effects.append((event.detail, event.path))
        self._render()
        self.event.emit(event)

    def _finished(self, take, world):
        self.runner.running = False
        self.go.setText('Run  F5')
        for name, step in take.steps.items():
            best = next((o for o in step.outputs if o.is_just), step.outputs[-1] if step.outputs else None)
            self.values[name] = (step.state, best)
        self._render()
        self.status.setText(f'{take.seconds:.2f} s  ·  ' + ('for real' if world.real else
                                                             'a test  ·  models simulated, Python runs'))
        self.done.emit(take)

    def _render(self):
        real = any(effect.done for effect, _ in self.effects) if self.effects else self.real.isChecked()
        pastes = [(effect, path) for effect, path in self.effects if effect.kind == 'paste']
        if len(pastes) > 1:
            caption = ('JOINS' if real else 'WOULD JOIN') + f' {len(pastes)} PASTES'
            names = ['/'.join([*path, effect.node or 'paste']) for effect, path in pastes[:5]]
            if len(pastes) > 5:
                names.append('…')
            tip = ('GRUVE joins these results with no separator.\n' + '\n'.join(names) +
                   '\nFor one result, keep paste only where you want the text delivered.')
        else:
            caption = 'PASTES' if real else 'WOULD PASTE'
            tip = ''
        if self.out_caption.text() != caption:
            self.out_caption.setStyleSheet(f'color:{theme.GOLD}' if tip else '')
            self.out_caption.setText(caption)
        self.out_caption.setToolTip(tip)
        self.pasted.setPlainText(''.join(effect.text for effect, _ in pastes))
        self.pasted.setPlaceholderText('What it pastes shows here.' if self.heard is None or self.runner.running
                                       else 'It pasted nothing.')
        if self.heard is None and not self.values:
            return self.trace.clear()
        width = max(map(len, ['heard', *self.order]), default=5)
        ink, muted, faint = theme.INK, theme.MUTED, theme.FAINT

        def line(name, state, value):
            shade = theme.STATES.get(state, faint)
            pad = '&nbsp;' * (width - len(name))
            if value is not None and value.is_just:
                extra = ''.join(f', <span style="color:{theme.SKY}">{html.escape(key)}</span>='
                                f'{html.escape(repr(item))}' for key, item in value.data.items() if key != 'traceback')
                shown = f'<span style="color:{ink}">Just({html.escape(repr(value.text))}{extra})</span>'
            elif value is not None:
                shown = f'<span style="color:{shade}">Nothing({html.escape(repr(value.why))})</span>'
            else:
                shown = f'<span style="color:{shade}">{ {"skipped": "not reached", "running": "…"}.get(state, state) }</span>'
            took = f' <span style="color:{faint}"># {value.took:.2f} s</span>' if value is not None and value.took >= 0.005 else ''
            return (f'&nbsp;&nbsp;&nbsp;&nbsp;<a href="node:{name}" style="color:{theme.MINT};text-decoration:none">'
                    f'{name}</a>{pad} <span style="color:{muted}">:=</span> {shown},{took}')

        lines = [f'<span style="color:{muted}">(</span>']
        if self.heard is not None:
            lines.append(line('heard', 'done', self.heard))
        lines += [line(name, *self.values.get(name, ('waiting', None))) for name in self.order]
        lines.append(f'<span style="color:{muted}">)</span>')
        for effect, path in self.effects:
            where = '/'.join([*path, effect.node or ''])
            detail = ''.join(f' {key}={value!r}' for key, value in effect.detail.items() if value)
            did = DID.get(effect.kind, effect.kind) if effect.done else f'would {effect.kind}'
            lines.append(f'<span style="color:{theme.GOLD}">{did}</span> '
                         f'<span style="color:{ink}">{html.escape(repr(effect.text))}</span>'
                         f'<span style="color:{faint}">{html.escape(detail)}  # {html.escape(where)}</span>')
        self.trace.setHtml('<div style="white-space:pre">' + '<br>'.join(lines) + '</div>')

    def text(self):
        """What the list shows, as plain text."""
        return self.trace.toPlainText()
