"""Click either end of a connection to change how its destination receives values."""
from dataclasses import replace

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QFrame, QInputDialog, QSizePolicy

from ...post.diagram import Wire
from .theme import Button, Choice, SKY, box, label

RULES = (
    ("Each arrival", "each", "Start a separate call for every value. Calls can overlap."),
    ("One at a time", "serial", "Queue arrivals in order and wait for the previous call."),
    ("First only", "first", "Take the first value and withdraw work with no other consumer."),
    ("First usable text", "race", "Skip blanks and failed candidate functions. Keep the first nonblank text."),
    ("Join all", "all", "Wait for every input to settle. Run once with .inputs in wire order."),
)


class Inputs(QFrame):
    action = Signal(str, object)

    def __init__(self):
        super().__init__()
        self.setObjectName("inputs")
        self.setStyleSheet("""
            QFrame#inputs {background:#1b2533; border:1px solid #303e51; border-radius:9px;}
            QFrame#inputs QPushButton {padding:4px 7px;}
            QFrame#inputs QComboBox {padding:4px 6px; min-width:110px;}
        """)
        row = box(self, gap=5, margin=(8, 6, 8, 6))
        self.title = label("", 14, SKY, 500)
        self.title.setMinimumWidth(15)
        self.title.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        row.addWidget(self.title, 1)
        self.rule = Choice("When values arrive")
        self.rule.setSizePolicy(QSizePolicy.Minimum, QSizePolicy.Fixed)
        self.rule.setFixedWidth(147)
        self.rule.activated.connect(self.change)
        row.addWidget(self.rule)
        self.open = Button("Enter graph", lambda: self.action.emit("open", self.key), name="Open node source")
        self.port = Button("Port…", self.rename_port, name="Choose named output")
        self.order = Button("Order", self.order_wires, name="Move wire in input order")
        self.out = Button("Return", self.toggle, name="Return this result")
        self.out.setCheckable(True)
        self.out.setToolTip("This graph names its returns. Only those branches run. Clear all returns to run every branch.")
        self.cut = Button("Remove", lambda: self.action.emit("remove", self.key), "danger")
        self.more = Button("•••", self.menu, name="Node and wire actions")
        for widget in (self.open, self.port, self.order, self.out, self.cut, self.more):
            row.addWidget(widget)
        # Swapping the selection must never resize the canvas under the pointer.
        self.ensurePolished()
        self.setMinimumHeight(14 + max(w.sizeHint().height() for w in (self.rule, self.more, self.title)))
        self.key = self.diagram = None

    def select(self, diagram, key, readonly):
        self.diagram, self.key = diagram, key
        edge = isinstance(key, tuple)
        b = self.item = diagram.names.get(key[0] if edge else key)
        if b and edge:
            w = b.wires[key[1]]
            title = f"{w.code()}  →  {b.name}"
            self.port.setText("Port · " + w.port[:10] if w.port else "Port…")
        elif b:
            title = b.name + ("   ·   " + b.path if b.path else
                              "   ·   One paste per recording" if b.kind == "paste" else "   ·   Original words")
        else:
            title = ("Example   ·   Choose a node to see its source." if readonly else
                     "Drag a file onto the graph. Drag an output dot to connect it.")
        self.title.setText(title)
        self.title.setToolTip(title)
        self.open.setVisible(bool(b and not edge and b.path.endswith(".post.py")))
        self.port.setVisible(edge)
        self.order.setVisible(bool(edge and len(b.wires) > 1))
        self.rule.setVisible(bool(b and b.kind != "source"))
        self.out.setVisible(bool(b and not edge and diagram.outputs))
        self.out.setChecked(bool(b and b.name in diagram.outputs))
        self.more.setVisible(bool(b))
        self.cut.setVisible(bool(b and b.kind != "source"))
        self.cut.setText("Disconnect" if edge else "Remove")
        self.cut.setAccessibleName(self.cut.text())
        if b:
            rules = [r for r in RULES if r[1] != "all" or b.kind != "paste"]
            self.rule.fill([(label, key) for label, key, _ in rules], b.when)
            for index, (_, _, help_text) in enumerate(rules):
                self.rule.setItemData(index, help_text, Qt.ToolTipRole)
            self.rule.setToolTip(next(info for _, mode, info in RULES if mode == b.when))
        for widget in (self.cut, self.port, self.rule, self.out, self.order):
            widget.setEnabled(not readonly)
        self.readonly = readonly

    def change(self, *_):
        b = replace(self.item, when=self.rule.currentData())
        self.action.emit("modify", (self.diagram.change(b), self.key))

    def toggle(self):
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
        text, ok = QInputDialog.getText(self, "Choose an output", "Output name from value.to(…)   ·   Blank receives all",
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

    def menu(self):
        self.action.emit("menu", (self.key, None))

    def populate(self, menu):
        b, key = self.item, self.key
        if isinstance(key, tuple):
            if not self.readonly:
                menu.addAction("Choose output port…").triggered.connect(self.rename_port)
                if len(b.wires) > 1:
                    menu.addAction("Change input order…").triggered.connect(self.order_wires)
                menu.addAction("Disconnect").triggered.connect(lambda: self.action.emit("remove", key))
            return
        if b.kind == "node":
            menu.addAction("Enter graph" if b.path.endswith(".post.py") else "Edit function").triggered.connect(
                lambda: self.action.emit("open", b.name))
            menu.addAction("Run just this file").triggered.connect(lambda: self.action.emit("trial", b.name))
            menu.addAction("Show uses").triggered.connect(lambda: self.action.emit("uses", b.name))
        if self.readonly:
            return
        if b.kind != "source":
            connect = menu.addMenu("Connect from")
            for other in self.diagram.boxes:
                if other != b and Wire(other.name) not in b.wires:
                    connect.addAction(other.name).triggered.connect(
                        lambda _, name=other.name: self.action.emit("connect", (name, b.name)))
            connect.setEnabled(bool(connect.actions()))
            for i, wire in enumerate(b.wires):
                menu.addAction("Inspect wire from " + wire.code()).triggered.connect(
                    lambda _, index=i: self.action.emit("pick", (b.name, index)))
        menu.addSeparator()
        if not self.diagram.outputs:
            menu.addAction("Limit the graph to this branch and its inputs").triggered.connect(self.toggle)
        menu.addAction("Rename binding…").triggered.connect(lambda: self.action.emit("rename", b.name))
        if b.kind != "source":
            menu.addAction("Remove from graph").triggered.connect(lambda: self.action.emit("remove", b.name))
