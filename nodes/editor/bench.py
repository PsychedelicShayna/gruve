"""Try words: what each name of the graph gets, and what would be pasted in the end."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QAbstractItemView, QHeaderView, QPlainTextEdit, QTableWidget, QTableWidgetItem, \
    QVBoxLayout, QWidget

from .cards import STATES
from .look import FAINT, INK, MINT, MUTED, RED, box, font, make_button, make_label, mono, name

SAID = {"value": "", "nothing": "nothing", "failed": "failed", "cancelled": "stopped", "idle": "not needed",
        "running": "…"}


class Words(QPlainTextEdit):
    run_wanted = Signal()

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter) and event.modifiers() & Qt.ControlModifier:
            self.run_wanted.emit()
        else:
            super().keyPressEvent(event)


class Bench(QWidget):
    run_wanted = Signal()
    stop_wanted = Signal()
    last_wanted = Signal()       # Show the last real run.
    node_chosen = Signal(str)
    place_chosen = Signal(str, int)

    def __init__(self):
        super().__init__()
        self.words = name(Words(), "Words to try")
        self.words.setProperty("look", "words")
        self.words.setPlaceholderText("Words to try, as if you had said them")
        self.words.setFont(font(14))
        self.words.setTabChangesFocus(True)
        self.words.setFixedHeight(62)
        self.words.run_wanted.connect(self.run_wanted)
        self.run = make_button("Run", self._press, "primary", tip="Run the current code, including unsaved changes (Ctrl+Enter).\n"
                               "GRUVE previews paste, copy, notify, append and other @effect functions.\n"
                               "Other Python runs normally and can write files or send data.")
        self.last = make_button("Last dictation", self.last_wanted.emit, "flat",
                                tip="Show what the last real dictation did in this graph")
        self.last.hide()
        side = QVBoxLayout()
        side.setSpacing(4)
        side.addWidget(self.run)
        side.addWidget(self.last)
        side.addStretch()
        row = box(gap=8)
        row.addWidget(self.words, 1)
        row.addLayout(side)
        notice = make_label("Run executes Python. Model calls send text to providers and may cost money.",
                            12, MUTED, called="Run notice", wraps=True)
        self.head = make_label("", 12, MUTED, called="Result note")

        self.table = name(QTableWidget(0, 3), "Results")
        self.table.horizontalHeader().hide()
        self.table.verticalHeader().hide()
        self.table.setShowGrid(False)
        self.table.setWordWrap(True)
        self.table.setSelectionBehavior(QAbstractItemView.SelectRows)
        self.table.setSelectionMode(QAbstractItemView.SingleSelection)
        self.table.setEditTriggers(QAbstractItemView.NoEditTriggers)
        self.table.setVerticalScrollMode(QAbstractItemView.ScrollPerPixel)
        self.table.horizontalHeader().setSectionResizeMode(0, QHeaderView.ResizeToContents)
        self.table.horizontalHeader().setSectionResizeMode(1, QHeaderView.Stretch)
        self.table.horizontalHeader().setSectionResizeMode(2, QHeaderView.ResizeToContents)
        self.table.horizontalHeader().setMaximumSectionSize(1200)
        self.table.verticalHeader().setMinimumSectionSize(22)
        self.table.cellClicked.connect(self._choose)
        self.rows = []  # (name, text) of each row, for the UI map.
        column = QVBoxLayout(self)
        column.setContentsMargins(12, 8, 12, 6)
        column.setSpacing(6)
        column.addLayout(row)
        column.addWidget(notice)
        column.addWidget(self.head)
        column.addWidget(self.table, 1)

    def _press(self):
        (self.stop_wanted if self.run.text() == "Stop" else self.run_wanted).emit()

    def show_running(self, is_running):
        self.run.setText("Stop" if is_running else "Run")

    def _choose(self, row, _):
        target = self.table.item(row, 0).data(Qt.UserRole)
        if isinstance(target, tuple):
            self.place_chosen.emit(*target)
        elif target:
            self.node_chosen.emit(target)

    # Results ------------------------------------------------------------------------------

    def show_rows(self, rows, note, *, is_stale=False):
        """Fill the list from (name, text, state, milliseconds, target), where a target is a node or (file, line)."""
        self.head.setText(note)
        self.head.setVisible(bool(note))
        self.rows = [(title, text) for title, text, *_ in rows]
        top = self.table.verticalScrollBar().value()
        self.table.setRowCount(len(rows))
        for number, (title, text, state, took, target) in enumerate(rows):
            is_last = state in ("paste", "effect")
            color = FAINT if is_stale else INK if is_last else STATES.get(state, MUTED)
            accent = FAINT if is_stale else MINT if is_last else RED if state == "failed" else MUTED
            for column, (said, tone, face) in enumerate((
                    (title, accent, font(13, 600 if is_last else 400)), (text, color, mono(12)),
                    ("" if took is None else f"{took} ms", FAINT, font(11)))):
                item = QTableWidgetItem(said)
                item.setForeground(QColor(tone))
                item.setFont(face)
                item.setTextAlignment(Qt.AlignTop | (Qt.AlignRight if column == 2 else Qt.AlignLeft))
                item.setData(Qt.UserRole, target)
                self.table.setItem(number, column, item)
        self.table.resizeRowsToContents()
        self.table.verticalScrollBar().setValue(top)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.table.resizeRowsToContents()

    def mark(self, id):
        """Show which row belongs to the selected node."""
        for row in range(self.table.rowCount()):
            if id and self.table.item(row, 0).data(Qt.UserRole) == id:
                self.table.selectRow(row)
                return
        self.table.clearSelection()


def make_rows(graph, prefix, events, effects, printed, done):
    """The rows of a run: every wire of the graph in the order of its lines, then what goes out, then how it ended.

    `prefix` is what the names of these nodes begin with in the run, if the graph is a node of another one.
    What a row at the end says as well is left out: an effect that worked, and what the whole graph returns.
    """
    rows, worked = [], {effect["node"] for effect in effects}
    for node in graph.nodes.values():
        event = events.get(prefix + node.id)
        is_said = node.kind == "return" and not prefix or not node.names and prefix + node.id in worked
        if event and (not is_said or event["state"] == "failed"):
            rows += _describe_node(node, event)
    rows += [("prints", event["text"], "print", None, event["node"].removeprefix(prefix).partition("/")[0])
             for event in printed]
    made = [(effect["node"].removeprefix(prefix).partition("/")[0], effect) for effect in effects]
    places = {id: number for number, id in enumerate(graph.nodes)}  # They come in the order in which they were done.
    for id, effect in sorted(made, key=lambda pair: places.get(pair[0], len(places))):
        if effect["name"] != "paste":
            title = f"would {effect['name']}" if effect["held"] else effect["name"]
            rows.append((title, " → ".join([effect["value"], *effect["others"]]), "effect", None, id))
    return rows + _describe_end(prefix, effects, done) if done else rows


def _describe_node(node, event):
    state, took, why = event["state"], event.get("took"), event.get("why") or ""
    if state == "value" and event.get("parts"):
        return [(wire, "nothing went this way" if value is None else value, "nothing" if value is None else "value",
                 took if not number else None, node.id) for number, (wire, value) in enumerate(event["parts"].items())]
    if state == "value":
        said = event["value"].rstrip("\n")
    elif why.startswith("did not run"):  # That is only a consequence. The row of the reason says what happened.
        said, state = why, "nothing"
    else:
        said = f"{SAID[state]}: {why}" if why and state != "idle" else SAID[state]
    return [(", ".join(node.names) or node.title, said, state, took, node.id)]


def _describe_end(prefix, effects, done):
    rows, is_held = [], all(effect["held"] for effect in effects)
    if done["paste"]:
        node = next(effect["node"] for effect in effects if effect["name"] == "paste")
        target = node.removeprefix(prefix).partition("/")[0] if node.startswith(prefix) else None
        rows.append(("would paste" if is_held else "pasted", done["paste"], "paste", None, target))
    if done["state"] == "failed":
        where = f"{done['file']}, line {done['line']}: " if done["file"] else ""
        rows.append(("failed", where + done["why"], "failed", None, (done["file"], done["line"])))
    elif not done["paste"]:
        said = "nothing"
        if done["returned"] is not None and done["paste"] is None:
            said = "nothing. Only what goes into `paste` is pasted."
        rows.append(("would paste" if is_held else "pasted", said, "nothing", None, None))
    return rows
