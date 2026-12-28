"""What is known about a node: what it takes, what it does, where it is written, and what it did last."""
from html import escape

from PySide6.QtCore import Signal
from PySide6.QtWidgets import (
    QCheckBox,
    QDoubleSpinBox,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QTextBrowser,
    QVBoxLayout,
    QWidget,
)

from . import look
from .pieces import ENDED


def write_signature(face, kind='node'):
    """The face of a node as it is written, with a color for each kind of word."""
    def say(text, tone):
        return f'<span style="color:{tone}">{escape(text)}</span>'

    words = [say(name, look.INK) for name in face.inputs]
    if face.many:
        words.append(say(f'*{face.many}', look.INK))
    words += [say(setting.name, look.MUTED) + say(f'={setting.value}', look.FAINT) for setting in face.settings]
    if not face.outputs:
        end = say(' → nothing goes on', look.MINT)
    elif face.outputs != ('',):
        end = ' → ' + say(' or '.join(face.outputs), look.SKY)
    else:
        end = ''
    name = say(face.name, look.GOLD if face.is_rule else look.SKY if kind == 'class' else look.INK)
    return f'<b>{name}</b>({", ".join(words)}){end}'


def write_doc(doc):
    """A doc string as it was meant: paragraphs, `names`, and indented code."""
    from inspect import cleandoc
    parts = []
    for block in cleandoc(doc).split('\n\n'):
        if block.startswith('    '):
            rows = '<br>'.join(escape(row[4:]).replace(' ', '&nbsp;') for row in block.split('\n'))
            parts.append(f'<p style="font-family:{look.CODE}; font-size:12px; color:{look.MUTED}">{rows}</p>')
        else:
            pieces = escape(' '.join(block.split())).split('`')
            text = ''.join(
                f'<span style="font-family:{look.CODE}; color:{look.SKY}">{piece}</span>' if place % 2 else piece
                for place, piece in enumerate(pieces)
            )
            parts.append(f'<p>{text}</p>')
    return ''.join(parts)


class About(QWidget):
    open_wanted = Signal(object)          # A Known, to go to where it is written.
    file_wanted = Signal(object)
    pretended = Signal(str, object)       # The path of a part, and {text, seconds} or None.

    def __init__(self, parent=None):
        super().__init__(parent, objectName='side')
        self.known, self.at, self.is_setting = None, '', False
        box = QVBoxLayout(self)
        box.setContentsMargins(14, 10, 14, 10)
        box.setSpacing(8)
        self.page = QTextBrowser()
        self.page.setOpenLinks(False)
        self.page.setAccessibleName('About this node')
        self.page.anchorClicked.connect(self._follow)
        box.addWidget(self.page, 1)
        self.pretend = QWidget()
        rows = QVBoxLayout(self.pretend)
        rows.setContentsMargins(0, 0, 0, 0)
        line = QHBoxLayout()
        self.is_pretending = QCheckBox('In a rehearsal, pretend it answers')
        self.is_pretending.setToolTip('Try what happens with a certain answer, or when it takes long')
        self.seconds = QDoubleSpinBox(minimum=0, maximum=60, singleStep=.5, decimals=1, suffix=' s', value=1)
        self.seconds.setAccessibleName('How long it pretends to take')
        line.addWidget(self.is_pretending, 1)
        line.addWidget(QLabel('after'))
        line.addWidget(self.seconds)
        rows.addLayout(line)
        self.answer = QLineEdit(placeholderText='Its own answer, only later')
        self.answer.setAccessibleName('The answer that it pretends to give')
        rows.addWidget(self.answer)
        box.addWidget(self.pretend)
        self.is_pretending.toggled.connect(self._tell)
        self.seconds.valueChanged.connect(self._tell)
        self.answer.textChanged.connect(self._tell)
        self.links = {}

    def _tell(self, *_):
        self.answer.setEnabled(self.is_pretending.isChecked())  # It stays there, so nothing moves under the pointer.
        self.seconds.setEnabled(self.is_pretending.isChecked())
        if self.is_setting:
            return
        value = {'seconds': self.seconds.value()} if self.is_pretending.isChecked() else None
        if value and self.answer.text():
            value['text'] = self.answer.text()
        self.pretended.emit(self.at, value)

    def _follow(self, link):
        target = self.links.get(link.toString())
        if target:
            self.open_wanted.emit(target) if hasattr(target, 'face') else self.file_wanted.emit(target)

    def show_node(self, shelf, known, at='', state=None, pretend=None, part=None):
        """`at` is where it stands in the run, if it stands on the canvas."""
        self.known, self.at, self.links = known, at, {}
        page = []
        if known:
            page.append(
                f'<p style="font-family:{look.CODE}; font-size:13px">{write_signature(known.face, known.kind)}</p>'
            )
            page.append(
                write_doc(known.face.doc)
                if known.face.doc
                else f'<p style="color:{look.FAINT}">It has no description. '
                'Write one in quotes below its first line.</p>'
            )
        elif part:
            page.append(
                f'<p><b>{escape(part.calls)}</b></p>'
                f'<p style="color:{look.RED}">There is no node with this name here.</p>'
            )
        if state and state.phase == 'nothing' and known and not shelf.true_face(known).outputs:
            state = None  # Nothing should come out of this one. What it did is listed below the canvas.
        if state and (
            state.count or state.act or state.phase == 'running' or state.phase in ENDED or state.phase == 'failed'
        ):
            page.append(self._write_state(state))
        if known:
            self.links['definition'] = known
            where = f'gruve · {known.path.name}' if known.is_library else str(known.path.relative_to(shelf.home))
            page.append(
                f'<p style="color:{look.FAINT}">Written in '
                f'<a href="definition" style="color:{look.SKY}">{escape(where)}</a>'
            )
            if not known.is_library:
                users = shelf.users(known.path)
                for place, path in enumerate(users[:6]):
                    self.links[f'user{place}'] = path
                names = ', '.join(
                    f'<a href="user{place}" style="color:{look.SKY}">{escape(str(path.relative_to(shelf.home)))}</a>'
                    for place, path in enumerate(users[:6])
                )
                if names:
                    page.append(f'<br>Used in {names}')
            page.append('</p>')
        self.page.setHtml(''.join(page))
        self.is_setting = True
        has_output = bool(
            at and known and known.kind == 'node' and shelf.true_face(known).outputs and not known.face.is_rule
        )
        self.pretend.setVisible(has_output)
        self.is_pretending.setChecked(bool(pretend))
        self.seconds.setValue((pretend or {}).get('seconds', 1))
        self.answer.setText((pretend or {}).get('text', ''))
        self._tell()
        self.is_setting = False

    @staticmethod
    def _write_state(state):
        words = ENDED.get(state.phase, '')
        if state.phase == 'running':
            words = 'working…'
        elif state.act:
            words = state.act if state.is_real else f'would {state.act}'
        elif state.phase == 'failed':
            words = 'failed'
        elif state.count:
            words = f'gave {state.count} values, the last was' if state.count > 1 else (
                f'gave {state.out}' if state.out else 'gave')
        text = escape(state.text).replace('\n', '<br>')
        tone = look.RED if state.phase == 'failed' else look.MINT
        rows = [
            (
                f'<p><span style="color:{tone}">In the last run it {words}</span>'
                if words[:4] in ('gave', 'work', 'woul', 'fail', 'pass')
                else f'<p><span style="color:{tone}">In the last run: {words}</span>'
            ),
            f'<br>{text}' if text else '',
            '</p>',
        ]
        scores = {name: value for name, value in state.facts.items() if isinstance(value, float) and 0 <= value <= 1}
        if scores:
            best = max(scores.values())
            rows.append('<table>')
            for name, value in scores.items():
                tone = look.MINT if value == best else look.WIRE
                bar = '▇' * max(1, round(14 * value))
                rows.append(f'<tr><td>{escape(name)}&nbsp;&nbsp;</td><td style="color:{tone}; font-size:9px">{bar}</td>'
                            f'<td style="color:{look.MUTED}">&nbsp;{value:.2f}</td></tr>')
            rows.append('</table>')
        return ''.join(rows)
