"""What is selected on the canvas, said in full: a node, an edge, or the graph itself.

A node shows the two things the source says about it, the name its output is bound to and the node
as it is written, and both can be changed here. What a node does when envelopes arrive is chosen on
the node and on every edge that leads into it, because that is where the question comes up.
"""
import html

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import (QButtonGroup, QComboBox, QFrame, QGridLayout, QHBoxLayout, QLabel, QLineEdit,
                               QPushButton, QVBoxLayout, QWidget)

from ...shape.post.wiring import GATES
from . import theme
from .source import ModelForm, find_call


def _caption(text):
    label = QLabel(text)
    label.setObjectName('caption')
    label.setFont(theme.font(11, 600))
    return label


class Inspector(QWidget):
    rename_wanted = Signal(str, str)
    text_wanted = Signal(str, str)
    gate_wanted = Signal(str, str)
    result_wanted = Signal(str)
    remove_wanted = Signal(list, list)
    definition_wanted = Signal(str)
    answer_chosen = Signal(str, object)

    def __init__(self):
        super().__init__()
        self.setObjectName('right')
        self.node = self.edge = None
        self.title = _caption('GRAPH')
        self.about = QLabel()
        self.about.setWordWrap(True)
        self.about.setTextFormat(Qt.RichText)
        self.about.setFont(theme.font(13))

        # The two things the source says about a node.
        self.name = QLineEdit()
        self.name.setFont(theme.mono(13, 600))
        self.name.setStyleSheet(f'color:{theme.MINT};')
        self.name.setToolTip('The name what this node gives is bound to. Other nodes use it to be fed by this one.')
        self.name.editingFinished.connect(self._renamed)
        self.text = QLineEdit()
        self.text.setFont(theme.mono(13))
        self.text.setToolTip('The node as it is written in the source. Enter writes it back.')
        self.text.editingFinished.connect(self._rewritten)
        self.model = QPushButton('Model…')
        self.model.setToolTip('Choose the model, its effort and tier. The same form opens on a double-click in the source.')
        self.model.clicked.connect(self._open_form)
        self.written = QWidget()
        self.written.setObjectName('right')
        row = QGridLayout(self.written)
        row.setContentsMargins(0, 0, 0, 0)
        row.setHorizontalSpacing(8)
        row.setVerticalSpacing(6)
        binds = QLabel(':=')
        binds.setFont(theme.mono(13))
        binds.setObjectName('muted')
        row.addWidget(self.name, 0, 0)
        row.addWidget(binds, 0, 1)
        row.addWidget(self.text, 1, 0, 1, 2)
        row.addWidget(self.model, 1, 2)
        row.setColumnStretch(0, 1)

        # What it does when envelopes arrive.
        self.gates = QWidget()
        self.gates.setObjectName('right')
        self.gate_group = QButtonGroup(self)
        self.gate_group.setExclusive(True)
        buttons = QHBoxLayout()
        buttons.setSpacing(4)
        for gate in GATES:
            button = QPushButton(gate)
            button.setObjectName('gate')
            button.setCheckable(True)
            button.setFont(theme.mono(12))
            button.setToolTip(GATES[gate])
            button.clicked.connect(lambda _=False, g=gate: self.gate_wanted.emit(self._gate_of, g))
            self.gate_group.addButton(button)
            buttons.addWidget(button)
        buttons.addStretch(1)
        self.gate_title = _caption('WHEN ENVELOPES ARRIVE')
        self.gate_about = QLabel()
        self.gate_about.setObjectName('muted')
        self.gate_about.setWordWrap(True)
        self.gate_about.setFont(theme.font(12))
        gates = QVBoxLayout(self.gates)
        gates.setContentsMargins(0, 4, 0, 0)
        gates.setSpacing(5)
        gates.addWidget(self.gate_title)
        gates.addLayout(buttons)
        gates.addWidget(self.gate_about)
        self._gate_of = None

        # What a decision answers while trying it out.
        self.answer_row = QWidget()
        self.answer_row.setObjectName('right')
        self.answer = QComboBox()
        self.answer.setFont(theme.font(12))
        self.answer.activated.connect(self._answered)
        answer = QHBoxLayout(self.answer_row)
        answer.setContentsMargins(0, 2, 0, 0)
        asked = QLabel('In a rehearsal it answers')
        asked.setObjectName('muted')
        asked.setFont(theme.font(12))
        answer.addWidget(asked)
        answer.addWidget(self.answer, 1)

        self.value = QLabel()
        self.value.setObjectName('card')
        self.value.setWordWrap(True)
        self.value.setTextFormat(Qt.RichText)
        self.value.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.value.setFont(theme.mono(12))

        self.definition = QPushButton('Definition')
        self.definition.setToolTip('Show where this node is written.  Enter, or double-click the node')
        self.definition.clicked.connect(lambda: self.node and self.definition_wanted.emit(self.node))
        self.result = QPushButton('Give this')
        self.result.setToolTip('Make what this node gives the result of the graph: what comes out when the graph is used as a node.')
        self.result.clicked.connect(lambda: self.node and self.result_wanted.emit(self.node))
        self.delete = QPushButton('Delete')
        self.delete.clicked.connect(self._delete)
        self.actions = QWidget()
        self.actions.setObjectName('right')
        actions = QHBoxLayout(self.actions)
        actions.setContentsMargins(0, 2, 0, 0)
        actions.setSpacing(6)
        for button in (self.definition, self.result):
            actions.addWidget(button)
        actions.addStretch(1)
        actions.addWidget(self.delete)

        line = QFrame()
        line.setFixedHeight(1)
        line.setStyleSheet(f'background:{theme.EDGE};')
        layout = QVBoxLayout(self)
        layout.setContentsMargins(14, 12, 14, 12)
        layout.setSpacing(8)
        for part in (self.title, self.written, self.about, self.gates, self.answer_row, self.value, self.actions):
            layout.addWidget(part)
        layout.addStretch(1)
        self.form = None
        self.show_graph(None)

    # What is shown.

    def _parts(self, *shown):
        for part in (self.written, self.gates, self.answer_row, self.value, self.actions):
            part.setVisible(part in shown)
        self._fit()

    def _fit(self):
        """Give every text that wraps the height it needs, so a small pane scrolls and does not squeeze it."""
        room = max(160, self.width() - 28)
        for label in (self.about, self.gate_about, self.value):
            label.setMinimumHeight(0)   # A label never reports less than its minimum, so that goes first.
            label.setFixedHeight(max(0, label.heightForWidth(room)))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self._fit()

    def show_broken(self, document):
        self.node = self.edge = None
        self.title.setText('GRAPH')
        self.about.setText(
            f'<div style="font-size:16px;font-weight:600">{html.escape(document.graph.name if document.graph else document.path.stem)}</div>'
            f'<div style="color:{theme.RED};margin-top:6px">{html.escape(str(document.problems[0]))}</div>'
            f'<div style="color:{theme.MUTED};margin-top:6px">The source cannot be read as it is. The canvas waits, and '
            'nothing on it can be changed until the source is put right. What is on disk is still the last text you saved.</div>')
        self._parts()

    def show_graph(self, document, take=None):
        self.node = self.edge = None
        self.title.setText('GRAPH')
        if document is None or document.graph is None:
            self._parts()
            self.about.setText(f'<span style="color:{theme.MUTED}">Choose a post-processor in the folders on the left.</span>')
            return
        graph = document.graph
        count = len(document.specs)
        gives = (f'gives <span style="color:{theme.MINT}">{html.escape(document.result)}</span>' if document.result
                 else 'gives nothing back')
        doc = html.escape(' '.join((graph.__doc__ or '').split()))
        self.about.setText(
            f'<div style="font-size:16px;font-weight:600">{html.escape(graph.name)}</div>'
            f'<div style="color:{theme.MUTED};margin-top:2px">{count} node{"s" if count != 1 else ""}  ·  {gives}</div>'
            + (f'<div style="margin-top:7px">{doc}</div>' if doc else '')
            + f'<div style="color:{theme.FAINT};margin-top:9px">Drag from a dot to wire. Drop on empty canvas, '
              'double-click it or press A to add a node. Delete removes what is selected.</div>')
        shown = []
        if take is not None:
            self.value.setText(_envelope_card('The graph gave', take.result, take.seconds))
            shown.append(self.value)
        self._parts(*shown)

    def show_node(self, document, name, take=None, answers=None):
        spec = next((spec for spec in document.specs if spec.name == name), None)
        if spec is None or name == 'heard':
            return self.show_heard(document, take) if name == 'heard' else self.show_graph(document, take)
        self.node, self.edge = name, None
        placed = document.placed(name)
        node = placed.node if placed else None
        locked = bool(document.loaded.cannot_rewrite)
        self.title.setText('NODE')
        self.name.setText(name)
        self.text.setText(spec.text)
        self.text.setCursorPosition(0)
        for field in (self.name, self.text):
            field.setReadOnly(locked)
        self.model.setVisible(find_call(spec.text, max(0, spec.text.find('(') + 1)) is not None
                              or 'Model(' in spec.text)
        self.model.setEnabled(not locked)
        if node is not None:
            kind = theme.KINDS.get(node.kind, theme.KINDS['python'])
            doc = html.escape(' '.join((node.__doc__ or '').split('\n\n')[0].split()))
            self.about.setText(
                f'<span style="color:{kind[0]}">●</span> <span style="color:{theme.MUTED}">{html.escape(node.shape)}'
                f'  ·  {html.escape(kind[1])}</span>' + (f'<div style="margin-top:5px">{doc}</div>' if doc else ''))
        else:
            self.about.setText(f'<span style="color:{theme.RED}">This node could not be read from the source.</span>')
        shown = [self.written, self.actions]
        if spec.inputs:
            self._show_gate(name, spec, f'WHEN ENVELOPES ARRIVE AT {name.upper()}', locked)
            shown.append(self.gates)
        options = self._options(node)
        if options is not None:
            chosen = (answers or {}).get(name)
            self.answer.clear()
            self.answer.addItem('what the stand-in model picks', None)
            for option in options:
                self.answer.addItem(str(option), option)
            self.answer.setCurrentIndex(max(0, self.answer.findData(chosen)) if chosen is not None else 0)
            shown.append(self.answer_row)
        step = take.steps.get(name) if take is not None else None
        if step is not None:
            best = next((o for o in step.outputs if o.is_just), step.outputs[-1] if step.outputs else None)
            self.value.setText(_envelope_card(f'{name} gave', best, step.seconds, step.state, step.runs))
            shown.append(self.value)
        self.definition.setText('Open the graph' if node is not None and node.kind == 'graph' else 'Definition')
        self.definition.setVisible(True)
        self.result.setVisible(True)
        self.result.setEnabled(not locked and document.result != name)
        self.result.setText('Given by the graph' if document.result == name else 'Give this')
        self.delete.setEnabled(not locked)
        self._parts(*shown)

    def show_heard(self, document, take=None):
        self.node = self.edge = None
        self.title.setText('INPUT')
        self.about.setText(
            '<div style="font-size:16px;font-weight:600">heard</div>'
            f'<div style="color:{theme.MUTED};margin-top:4px">The one way in: what you said, as an envelope. '
            'A graph has no fixed way out. A node such as paste does something with the text, and the graph '
            'can end without one.</div>')
        shown = []
        if take is not None:
            self.value.setText(_envelope_card('heard', take.heard, None))
            shown.append(self.value)
        self._parts(*shown)

    def show_edge(self, document, key, take=None):
        source, output, target = key
        spec = next((spec for spec in document.specs if spec.name == target), None)
        if spec is None:
            return self.show_graph(document, take)
        self.node, self.edge = None, key
        locked = bool(document.loaded.cannot_rewrite)
        self.title.setText('EDGE')
        start = source + (f'.{output}' if output else '')
        others = len(spec.inputs) - 1
        meets = (f'It meets {others} other edge{"s" if others != 1 else ""} at {html.escape(target)}.' if others
                 else f'It is the only edge into {html.escape(target)}.')
        used = sum(1 for other in document.specs for name, out in other.inputs if (name, out) == (source, output))
        forks = f' The name <b>{html.escape(start)}</b> is used {used} times: one output, {used} edges.' if used > 1 else ''
        self.about.setText(
            f'<div style="font-family:monospace;font-size:14px"><span style="color:{theme.MINT}">{html.escape(start)}</span>'
            f' <span style="color:{theme.MUTED}">→</span> {html.escape(target)}</div>'
            f'<div style="color:{theme.MUTED};margin-top:5px">An edge is one use of a name. {meets}{forks}</div>')
        self._show_gate(target, spec, f'WHEN ENVELOPES ARRIVE AT {target.upper()}', locked)
        shown = [self.gates, self.actions]
        if take is not None:
            outputs = [take.heard] if source == 'heard' else take.steps[source].outputs if source in take.steps else []
            went = [o for o in outputs if o.is_just and (output is None or output in o.route)]
            self.value.setText(_envelope_card('It carried', went[0], None) if went
                               else f'<span style="color:{theme.MUTED}">Nothing went along this edge in the last run.</span>')
            shown.append(self.value)
        self.definition.setVisible(False)
        self.result.setVisible(False)
        self.delete.setEnabled(not locked)
        self._parts(*shown)

    def _show_gate(self, name, spec, title, locked):
        self._gate_of = name
        self.gate_title.setText(title)
        for button in self.gate_group.buttons():
            button.setChecked(button.text() == spec.gate)
            button.setEnabled(not locked)
        many = len(spec.inputs) > 1
        self.gate_about.setText(GATES.get(spec.gate, '') + ('' if many or spec.gate != 'each' else
                                '  With one edge this only matters if that edge brings more than one envelope.'))

    def _options(self, node):
        """The answers a decision node can be told to give in a rehearsal, or None if it is not one."""
        if node is None or node.kind != 'decide':
            return None
        if node.name == 'judge':
            return list(node.outputs)
        if node.name == 'score':
            return [1.0, 0.75, 0.5, 0.25, 0.0]
        return None

    # What was typed or pressed.

    def _renamed(self):
        if self.node and self.name.text().strip() and self.name.text().strip() != self.node:
            self.rename_wanted.emit(self.node, self.name.text().strip())

    def _rewritten(self):
        if self.node and self.text.isModified() and self.text.text().strip():
            self.text.setModified(False)
            self.text_wanted.emit(self.node, self.text.text().strip())

    def _answered(self, index):
        if self.node:
            self.answer_chosen.emit(self.node, self.answer.itemData(index))

    def _delete(self):
        if self.node:
            self.remove_wanted.emit([self.node], [])
        elif self.edge:
            self.remove_wanted.emit([], [self.edge])

    def _open_form(self):
        text = self.text.text()
        place = text.find('Model(')
        found = find_call(text, place + 1) if place >= 0 else None
        if found is None:
            return
        self._span = [found[0], found[1]]
        self.form = ModelForm(found[2], found[3], self)
        self.form.chosen.connect(self._form_chose)
        self.form.move(self.model.mapToGlobal(self.model.rect().bottomLeft()).x() - 300,
                       self.model.mapToGlobal(self.model.rect().bottomLeft()).y() + 6)
        self.form.show()

    def _form_chose(self, written):
        text = self.text.text()
        text = text[:self._span[0]] + written + text[self._span[1]:]
        self._span[1] = self._span[0] + len(written)
        self.text.setText(text)
        if self.node:
            self.text_wanted.emit(self.node, text)


def _envelope_card(title, envelope, seconds, state=None, runs=1):
    """An envelope in full: its text, what was added to it, and the nodes it came through."""
    muted, faint = theme.MUTED, theme.FAINT
    took = f'  ·  {seconds:.2f} s' if seconds else ''
    again = f'  ·  ran {runs} times' if runs and runs > 1 else ''
    head = f'<div style="color:{faint};font-family:sans-serif">{html.escape(title)}{took}{again}</div>'
    if envelope is None:
        said = {'skipped': 'It was not reached.', 'cancelled': 'It was cancelled: its result was no longer wanted.',
                'running': 'It is working.', 'waiting': 'It has not run.'}.get(state, 'Nothing.')
        return head + f'<div style="color:{theme.STATES.get(state, muted)};margin-top:4px">{said}</div>'
    if not envelope.is_just:
        shade = theme.RED if envelope.failed else muted
        return head + (f'<div style="color:{shade};margin-top:4px">Nothing'
                       + (f' · {html.escape(str(envelope.why))}' if envelope.why else '') + '</div>')
    lines = [head, f'<div style="margin-top:4px">{html.escape(envelope.text) or "(empty text)"}</div>']
    data = {key: value for key, value in envelope.data.items() if key != 'traceback'}
    if data:
        lines.append('<div style="margin-top:5px">' + '  '.join(
            f'<span style="color:{theme.SKY}">{html.escape(str(key))}</span>'
            f'<span style="color:{muted}">=</span>{html.escape(repr(value))}' for key, value in data.items()) + '</div>')
    if envelope.route:
        lines.append(f'<div style="color:{theme.GOLD};margin-top:5px">leaves through {html.escape(" and ".join(envelope.route))}</div>')
    if envelope.parts:
        lines.append(f'<div style="color:{muted};margin-top:5px">{len(envelope.parts)} parts: '
                     + html.escape(' | '.join(' '.join(part.text.split())[:40] for part in envelope.parts if part.is_just)) + '</div>')
    if envelope.trail:
        lines.append(f'<div style="color:{faint};margin-top:5px">came through {html.escape(" → ".join(envelope.trail))}</div>')
    return ''.join(lines)
