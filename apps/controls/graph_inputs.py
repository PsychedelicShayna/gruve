"""The inspector bar under the canvas: what is selected, when it runs and what it returns.

The bar is always there and always 38 pixels high. A selection changes what it says, never
its size, so choosing a node cannot resize the canvas or move anything under the pointer.
"""
from dataclasses import replace

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QCheckBox, QFrame, QInputDialog, QSizePolicy

from ...post.diagram import Wire
from .theme import GLYPHS, GOLD, INK, MINT, MUTED, SKY, VIOLET, Button, Choice, Elided, box, font, label

HEIGHT = 38
RULES = (
    ("Each arrival", "each", "Start a separate call for every value. Calls can overlap."),
    ("One at a time", "serial", "Queue arrivals in order and wait for the previous call."),
    ("First only", "first", "Take the first value and withdraw work with no other consumer."),
    ("First usable text", "race", "Skip blanks and failed candidate functions. Keep the first nonblank text."),
    ("Join all", "all", "Wait for every input to settle. Run once with .inputs in wire order."),
)
HINT = "Right-click to add a node."
MORE = "Right-click to add a node. Drag from a dot to connect. Scroll zooms, and a drag on the background pans."


class Inputs(QFrame):
    action = Signal(str, object)

    def __init__(self, nested=lambda node: False):
        super().__init__()
        self.nested = nested  # Whether a node's file is itself a graph. Only the page reads files.
        self.setObjectName("inputs")
        self.setFixedHeight(HEIGHT)
        self.setStyleSheet("""
            QFrame#inputs {background:#19212d; border:0; border-top:1px solid #303e51;}
            QFrame#inputs QPushButton {padding:3px 9px;}
            QFrame#inputs QComboBox {padding:3px 8px;}
        """)
        row = box(self, gap=10, margin=(11, 0, 11, 0))
        self.mark = label("", 14, SKY)
        self.title = Elided("", 13, INK, 600)
        self.title.least = 84
        self.detail = label("", 12, MUTED)
        self.detail.setMinimumWidth(1)
        self.detail.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.runs = label("Runs", 12, MUTED)
        self.rule = Choice("When values arrive")
        self.rule.setFont(font(13))
        self.rule.setFixedSize(188, 28)
        self.rule.activated.connect(self.change)
        self.out = QCheckBox("Return this result")
        self.out.setFont(font(13))
        self.out.setToolTip("Named returns limit the run to their branches. Clear every return to run all branches.")
        self.out.clicked.connect(self.toggle)
        self.port = Button("Port…", self.rename_port, name="Choose named output")
        self.order = Button("Input order…", self.order_wires, name="Move wire in input order")
        self.open = Button("Enter graph", lambda: self.action.emit("open", self.key), name="Open the nested graph")
        self.trial = Button("Test this node", lambda: self.action.emit("trial", self.key), "link")
        for widget in (self.port, self.order, self.open, self.trial):
            widget.setFont(font(13, 500))
            widget.setFixedHeight(28)
        row.addWidget(self.mark)
        row.addWidget(self.title)
        for widget in (self.runs, self.rule, self.out, self.port, self.order):
            row.addWidget(widget)
        row.addWidget(self.detail, 1)
        row.addWidget(self.open)
        row.addWidget(self.trial)
        self.key = self.diagram = self.item = None
        self.readonly = False
        self.timed = self.function = False
        self.select(None, None, False)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.adapt()

    def adapt(self):
        """In a narrow pane the settings stay and the extras go. Both extras are also in the node's menu."""
        wide = self.width()
        self.runs.setVisible(self.timed and wide >= 440)  # Without the word the box beside it says nothing.
        self.trial.setVisible(self.function and wide >= 560)
        self.trial.setText("Test this node" if wide >= 700 else "Test node")
        self.rule.setFixedWidth(188 if wide >= 700 else 150)

    def select(self, diagram, key, readonly):
        self.diagram, self.key, self.readonly = diagram, key, readonly
        edge = isinstance(key, tuple)
        b = self.item = diagram.names.get(key[0] if edge else key) if diagram else None
        function = bool(b and not edge and b.kind == "node")
        mark, tint, detail = "", SKY, ""
        if b and edge:
            w = b.wires[key[1]]
            title = f"{w.code()}  →  {b.name}"
            self.port.setText("Port · " + w.port[:12] if w.port else "Port…")
        elif b:
            title = {"source": "Transcript", "paste": "Paste"}.get(b.kind, b.name)
            mark = GLYPHS[{"source": "input", "paste": "paste"}.get(b.kind, "function")]
            tint = {"source": MINT, "paste": GOLD}.get(b.kind, VIOLET if self.nested(b) else SKY)
            detail = "Input. No settings." if b.kind == "source" else ""
        else:
            title, detail = "", "Nothing selected.  " + HINT
        self.mark.setText(mark)
        self.mark.setStyleSheet(f"background:transparent; color:{tint}")
        self.mark.setVisible(bool(mark))
        self.title.setText(title)
        self.title.setVisible(bool(title))
        self.detail.setText(detail)
        self.detail.setToolTip(detail if b else MORE)
        self.open.setVisible(function and bool(self.nested(b)))
        self.timed, self.function = bool(b and b.kind != "source"), function
        self.port.setVisible(bool(b and edge))
        self.order.setVisible(bool(b and edge and len(b.wires) > 1))
        timed = self.timed
        self.rule.setVisible(timed)
        self.adapt()
        self.out.setVisible(bool(b and not edge and b.kind != "source"))
        self.out.setChecked(bool(b and b.name in diagram.outputs))
        if timed:
            rules = [r for r in RULES if r[1] != "all" or b.kind != "paste"]
            self.rule.fill([(text, mode) for text, mode, _ in rules], b.when)
            for index, (_, _, help_text) in enumerate(rules):
                self.rule.setItemData(index, help_text, Qt.ToolTipRole)
            self.rule.setToolTip(next(info for _, mode, info in RULES if mode == b.when))
        for widget in (self.port, self.rule, self.out, self.order):
            widget.setEnabled(not readonly)

    def change(self, *_):
        b = replace(self.item, when=self.rule.currentData())
        self.action.emit("modify", (self.diagram.change(b), self.key))

    def toggle(self, *_):
        name = self.item.name
        outputs = list(self.diagram.outputs)
        if name in outputs:
            outputs.remove(name)
        else:
            outputs.append(name)
        self.action.emit("modify", (replace(self.diagram, outputs=tuple(outputs)), name))

    def rename_port(self):
        name, index = self.key
        old = self.item.wires[index]
        text, ok = QInputDialog.getText(self, "Output port", "Name of one field of the class the node returns   ·   Blank receives the whole value",
                                        text=old.port)
        if ok:
            wires = list(self.item.wires)
            wires[index] = Wire(old.name, text)
            self.action.emit("rewire", (self.key, wires))

    def order_wires(self):
        name, index = self.key
        number, ok = QInputDialog.getInt(self, "Input order", "Position in value.inputs", index+1, 1, len(self.item.wires))
        if ok:
            wires = list(self.item.wires)
            wires.insert(number-1, wires.pop(index))
            self.action.emit("rewire", ((name, number-1), wires))
