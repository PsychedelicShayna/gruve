"""Click either end of a connection to change how its destination receives values."""
from dataclasses import replace

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QFrame, QInputDialog, QMenu, QSizePolicy

from ...post.diagram import Wire
from .theme import Button, Choice, SKY, box, label

RULES = (
    ("Each arrival", "each", "Start a separate call for every value. Calls can overlap."),
    ("One at a time", "serial", "Queue arrivals in order and wait for the previous call."),
    ("First only", "first", "Take the first value and withdraw work with no other consumer."),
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
        self.open = Button("Open", lambda: self.action.emit("open", self.key), name="Open node source")
        self.port = Button("Port…", self.rename_port, name="Choose named output")
        self.order = Button("Order", self.order_wires, name="Move wire in input order")
        self.out = Button("Return", self.toggle, name="Return this result")
        self.out.setCheckable(True)
        self.out.setToolTip("Include this node in process = graph(…). Only returned nodes and their inputs run.")
        self.cut = Button("Remove", lambda: self.action.emit("remove", self.key), "danger")
        self.more = Button("•••", self.menu, name="Node and wire actions")
        for widget in (self.open, self.port, self.order, self.out, self.cut, self.more):
            row.addWidget(widget)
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
            title = ("Read-only example   ·   Double-click a node to see its Python." if readonly else
                     "Drag a file onto the graph. Drag an output dot to connect it.")
        self.title.setText(title)
        self.title.setToolTip(title)
        self.open.setVisible(bool(b and not edge and b.kind == "node"))
        self.port.setVisible(edge)
        self.order.setVisible(bool(edge and len(b.wires) > 1))
        self.rule.setVisible(bool(b and b.kind != "source"))
        self.out.setVisible(bool(b and not edge))
        self.out.setChecked(bool(b and b.name in diagram.outputs))
        self.more.setVisible(bool(b and not edge))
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
        menu = QMenu(self)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        b = self.item
        if b.kind == "node":
            menu.addAction("Run just this file").triggered.connect(lambda: self.action.emit("trial", b.name))
            menu.addAction("Show uses").triggered.connect(lambda: self.action.emit("uses", b.name))
        if b.kind != "paste":
            add = menu.addAction("Add branch…")
            add.triggered.connect(lambda: self.action.emit("add", (b.name, None)))
            add.setEnabled(not self.readonly)
        if b.kind != "source":
            connect = menu.addMenu("Connect from")
            connect.setEnabled(not self.readonly)
            for other in self.diagram.boxes:
                if other != b and other.kind != "paste":
                    connect.addAction(other.name).triggered.connect(
                        lambda _, name=other.name: self.action.emit("connect", (name, b.name)))
            for i, wire in enumerate(b.wires):
                menu.addAction("Inspect wire from " + wire.code()).triggered.connect(
                    lambda _, index=i: self.action.emit("pick", (b.name, index)))
        rename = menu.addAction("Rename binding…")
        rename.triggered.connect(lambda: self.action.emit("rename", b.name))
        rename.setEnabled(not self.readonly)
        menu.popup(self.more.mapToGlobal(self.more.rect().bottomLeft()))
