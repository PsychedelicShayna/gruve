"""Try a graph on any text, and read the result as the tuple it is.

The run is a rehearsal: models are stand-ins and nothing is pasted, spoken or written. What each
node gave is listed by the name it is bound to, as the source would read with its values filled in.
"""
import html
import threading

from PySide6.QtCore import QObject, Qt, QUrl, Signal
from PySide6.QtWidgets import QComboBox, QHBoxLayout, QLabel, QMenu, QPlainTextEdit, QPushButton, QTextBrowser, QVBoxLayout, QWidget

from ...shape.post.envelope import Just
from ...shape.post.running import run
from ...shape.post.world import Rehearsal
from . import theme

SAMPLES = (
    'um so I think   we should uh ship it it today',
    'open the browser',
    'note buy oat milk on the way home',
    'okay so the the thing is, you know, the canvas should be the source and uh the source should be the canvas',
    'is this a question',
)
PACES = (('As slow as the real models', 1.0), ('Five times faster', 0.2), ('At once', 0.0))
IDLE = 'Nothing leaves this window: models are stand-ins, and a paste is only written down.'


class Runner(QObject):
    """Runs a graph in a thread of its own and hands every event to the window's thread."""
    happened = Signal(object)
    finished = Signal(object, object)

    def __init__(self):
        super().__init__()
        self._stop = threading.Event()
        self.running = False

    def start(self, graph, text, speed, answers):
        self._stop = stop = threading.Event()
        self.running = True
        world = Rehearsal(speed=speed, answers=answers)

        def work():
            take = run(graph, Just(text), world, report=self.happened.emit, stopped=stop.is_set, limit=120)
            self.finished.emit(take, world)
        threading.Thread(target=work, daemon=True, name='post:try').start()

    def stop(self):
        self._stop.set()


class Trying(QWidget):
    picked = Signal(str)      # The name of a node clicked in the list.
    started = Signal()
    event = Signal(object)
    done = Signal(object)

    def __init__(self):
        super().__init__()
        self.setObjectName('trying')
        self.runner = Runner()
        self.runner.happened.connect(self._happened)
        self.runner.finished.connect(self._finished)
        self.answers = {}   # Name of a judge or score node -> the answer it gives in a rehearsal.
        self.order, self.values, self.effects, self.heard = [], {}, [], None

        self.said = QPlainTextEdit(SAMPLES[0])
        self.said.setFont(theme.font(14))
        self.said.setPlaceholderText('What was said. Any text: type it, paste it, or pick a sample.')
        self.said.setFixedHeight(64)
        self.said.setTabChangesFocus(True)
        self.go = QPushButton('Run  F5')
        self.go.setObjectName('primary')
        self.go.clicked.connect(self.toggle)
        samples = QPushButton('Samples')
        menu = QMenu(samples)
        for sample in SAMPLES:
            menu.addAction(sample if len(sample) < 60 else sample[:57] + '…', lambda s=sample: self.said.setPlainText(s))
        samples.setMenu(menu)
        self.pace = QComboBox()
        for label, _ in PACES:
            self.pace.addItem(label)
        self.pace.setCurrentIndex(1)
        self.pace.setFixedWidth(210)
        self.pace.setToolTip('How long the stand-in models take. The order they answer in stays the same.')
        self.status = QLabel(IDLE)
        self.status.setObjectName('muted')
        self.status.setFont(theme.font(12))
        self.trace = QTextBrowser()
        self.trace.setOpenLinks(False)
        self.trace.setLineWrapMode(QTextBrowser.NoWrap)   # One name on one line, like the source.
        self.trace.setFont(theme.mono(12))
        self.trace.anchorClicked.connect(lambda url: self.picked.emit(url.path()))
        self.trace.setPlaceholderText('Run it, and every name of the graph is listed here with the envelope its node gave.')

        caption = QLabel('TRY')
        caption.setObjectName('caption')
        caption.setFont(theme.font(11, 600))
        buttons = QVBoxLayout()
        buttons.setSpacing(6)
        buttons.addWidget(self.go)
        buttons.addWidget(samples)
        top = QHBoxLayout()
        top.setSpacing(8)
        top.addWidget(self.said, 1)
        top.addLayout(buttons)
        under = QHBoxLayout()
        under.addWidget(caption)
        under.addWidget(self.status, 1)
        under.addWidget(self.pace)
        layout = QVBoxLayout(self)
        layout.setContentsMargins(12, 10, 12, 10)
        layout.setSpacing(8)
        layout.addLayout(under)
        layout.addLayout(top)
        layout.addWidget(self.trace, 1)
        self.graph = None

    def set_graph(self, graph, order):
        self.graph, self.order = graph, order
        self.go.setEnabled(graph is not None)

    def kept(self):
        """What the list shows now, to show again when its graph is opened again."""
        return self.heard, dict(self.values), list(self.effects), self.status.text()

    def kept_from(self, take, status):
        """The same for a run that was not made here, such as the run of a graph inside another."""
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
        elif self.graph is not None:
            self.start()

    def start(self):
        if self.runner.running or self.graph is None:
            return
        self.values, self.effects, self.heard = {}, [], None
        self.go.setText('Stop')
        self.status.setText('Running…')
        self.started.emit()
        self.runner.start(self.graph, self.said.toPlainText(), PACES[self.pace.currentIndex()][1], dict(self.answers))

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
        did = ', '.join(f'would {effect.kind}' for effect, _ in self.effects) or 'did nothing to the world'
        self.status.setText(f'{take.seconds:.2f} s  ·  {did}  ·  a rehearsal: no model was asked, nothing was pasted')
        self.done.emit(take)

    def _render(self):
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
            lines.append(f'<span style="color:{theme.GOLD}">would {effect.kind}</span> '
                         f'<span style="color:{ink}">{html.escape(repr(effect.text))}</span>'
                         f'<span style="color:{faint}">{html.escape(detail)}  # {html.escape(where)}</span>')
        self.trace.setHtml('<div style="white-space:pre">' + '<br>'.join(lines) + '</div>')

    def text(self):
        """What the list shows, as plain text."""
        return self.trace.toPlainText()
