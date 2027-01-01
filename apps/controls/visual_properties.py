"""The sidebar on the right: everything about what is selected, without any code.

Each property is a value or an input. As a value it has a field here. As an input it has a square
socket on the node, and the field shows what is wired to it. Below are one checkbox for each input
that can be passed on, and the outputs with what they carry.
"""
from __future__ import annotations

import json
from pathlib import Path

from PySide6.QtCore import QEvent, Qt, QTimer
from PySide6.QtGui import QFontMetrics
from PySide6.QtWidgets import (
    QApplication, QCheckBox, QComboBox, QCompleter, QFileDialog, QFrame, QLineEdit, QPlainTextEdit, QScrollArea, QSizePolicy, QSpinBox, QWidget,
)

from ...nodes import presets, types
from ...nodes.graph import BACK, INTO, Link, Param, Result
from ...nodes.spec import MISSING, NodeProblem, humane
from ...post import catalog
from . import graph_menus
from .model_list import Lister
from .model_browser import Browser
from .theme import GLYPHS, INK, MUTED, RED, Button, Choice, Elided, Segmented, box, caption, font, label, line, rule
from .theme import STYLE as THEME
from .visual_canvas import tint, words

TYPES = ["str", "list[dict[str, str]]", "dict[str, str]", "dict[str, Any]", "list[str]", "list[Any]", "int", "float", "bool", "Endpoint", "Any"]
MEANS = {"str": "Text", "list[dict[str, str]]": "A conversation: a list of turns", "dict[str, str]": "One turn, or names with texts",
         "dict[str, Any]": "Names with values of any kind", "list[str]": "A list of texts", "list[Any]": "A list of anything",
         "int": "A whole number", "float": "A number", "bool": "Yes or no", "Endpoint": "A model and its settings", "Any": "Anything"}
COMPANY = {"ANTHROPIC": "anthropic", "OPENAI": "openai", "CODEX": "openai", "OPENROUTER": "openrouter", "NEOPROXY": "neoproxy"}
STYLE = """
QFrame#properties {background:#19212d; border:1px solid #303e51; border-radius:10px;}
QLineEdit, QPlainTextEdit, QComboBox, QSpinBox {padding:5px 9px;}
QFrame#item {background:#1e2835; border:1px solid #2e3c4f; border-radius:8px;}
"""


class Tick(QCheckBox):
    """The whole row can be clicked, not only the small box."""

    def __init__(self, text):
        super().__init__(text)
        self.setFont(font(12))
        self.setCursor(Qt.PointingHandCursor)
        self.setMinimumHeight(26)

    def hitButton(self, pos):
        return self.rect().contains(pos)


class Long(QPlainTextEdit):
    """A text field that grows with its text."""

    def __init__(self, most=260, mono=False):
        super().__init__()
        self.most = most
        self.setFont(font(12 if mono else 13))
        self.setTabChangesFocus(True)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.textChanged.connect(self.grow)
        self.grow()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.grow()

    def grow(self):
        rows = sum(max(1, self.document().findBlockByNumber(i).layout().lineCount()) for i in range(self.blockCount()))
        self.setFixedHeight(min(self.most, max(62, rows * QFontMetrics(self.font()).lineSpacing() + 22)))


LIST = ("QAbstractItemView { background:#1d2633; color:#eaf1ff; border:1px solid #414f61; outline:0; }"
        "QAbstractItemView::item { padding:6px 10px; } QAbstractItemView::item:selected { background:#315052; color:#cbfff0; }")


class Free(QComboBox):
    """A list to choose from, where anything else can be typed as well."""

    def __init__(self, name, rows=(), hints=None):
        super().__init__()
        self.setEditable(True)
        self.setAccessibleName(name)
        self.setInsertPolicy(QComboBox.NoInsert)
        self.setFont(font(13))
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Fixed)
        self.lineEdit().setFont(font(13))
        self.lineEdit().setStyleSheet("background:transparent; border:0; padding:0;")
        self.fill(rows, hints)
        self.lineEdit().textEdited.connect(lambda _: QTimer.singleShot(0, self, self.settle))

    def settle(self):
        """A list with only what was typed says nothing, and it lies over the field."""
        if self.completer().completionCount() == 1 and self.completer().currentCompletion() == self.currentText():
            self.completer().popup().hide()

    def fill(self, rows, hints=None):
        """New rows, which can arrive while somebody types. The text, the cursor and what is marked stay."""
        rows = list(rows)
        if rows == [self.itemText(index) for index in range(self.count())]:
            return
        line_, text = self.lineEdit(), self.currentText()
        cursor, start, marked = line_.cursorPosition(), line_.selectionStart(), len(line_.selectedText())
        self.blockSignals(True)
        self.clear()
        for row in rows:
            self.addItem(row)
            if hints and row in hints:
                self.setItemData(self.count() - 1, hints[row], Qt.ToolTipRole)
        self.completer().setFilterMode(Qt.MatchContains)
        self.completer().setCompletionMode(QCompleter.PopupCompletion)
        self.completer().popup().setFont(font(13))
        self.completer().popup().setStyleSheet(THEME + LIST)  # A window of its own, which the style of the page does not reach.
        self.setEditText(text)
        line_.setSelection(start, marked) if marked else line_.setCursorPosition(cursor)
        self.blockSignals(False)

    def wheelEvent(self, event):
        event.ignore()


def group_providers(combo, proxy):
    """The providers GRUVE calls itself, with your keys, and apart from them the one that goes through NeoProxy."""
    row = combo.findData(proxy)
    combo.insertSeparator(row)
    combo.insertItem(row + 1, "Through a proxy")
    combo.model().item(row + 1).setEnabled(False)
    combo.insertItem(0, "Direct, with your own key or sign-in")
    combo.model().item(0).setEnabled(False)


class Properties(QFrame):
    def __init__(self, editor):
        super().__init__()
        self.editor = editor
        self.setObjectName("properties")
        self.setStyleSheet(STYLE)
        self.setMinimumWidth(380)
        outer = box(self, vertical=True, margin=1)
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        outer.addWidget(self.scroll)
        self.shape_shown = None
        self.updaters, self.fields = [], {}
        self.lister = Lister(self)
        self.lister.listed.connect(self.listed)
        self.browser, self.browsing = Browser(self, editor.root.parent / "curated-models.json"), None
        self.browser.chosen.connect(self.browsed)
        self.models = []

    # What is shown ---------------------------------------------------------------------------

    def display(self, *, focus=None):
        """Show what is selected now. While you type in a field, that field is left alone."""
        editor = self.editor
        chosen = [name for name in editor.selection if isinstance(name, str)]
        shape = self.describe(chosen)
        if shape == self.shape_shown:
            for update in self.updaters:
                update()
        else:
            top = self.scroll.verticalScrollBar().value() if self.shape_shown and shape[:2] == self.shape_shown[:2] else 0
            self.shape_shown = shape
            now = QApplication.focusWidget()
            held = next((key for key, field in self.fields.items() if now and (field is now or field.isAncestorOf(now))), None) \
                if now and self.isAncestorOf(now) else None
            self.build(chosen)
            if held is not None:  # Without this the focus goes to the button that leaves Studio.
                (self.fields.get(held) or self.editor.canvas).setFocus()
            QTimer.singleShot(0, self, lambda: self.scroll.verticalScrollBar().setValue(top))
        if focus and focus in self.fields:
            self.fields[focus].setFocus()

    def describe(self, chosen):
        """What decides which fields there are. Values are not part of it."""
        editor, graph = self.editor, self.editor.graph
        if len(chosen) != 1:
            return "graph", str(editor.doc.path), len(chosen), tuple(sorted(editor.typing.problems.items())), graph.results is None
        name = chosen[0]
        if name == INTO:
            return "input", str(editor.doc.path), tuple((p.setting, p.type) for p in graph.params), tuple(p.name for p in graph.params)
        if name == BACK:
            return "return", str(editor.doc.path), tuple(r.name for r in graph.results or ()), \
                tuple(editor.typing.takes.get((BACK, r.name)) for r in graph.results or ())
        node = graph.names[name]
        kind = tuple(str(node.values.get(f.name, f.default)) for f in getattr(editor.specs.get(node.type), "fields", ()) if f.name == "provider")
        return name, str(editor.doc.path), node.type, tuple(node.dynamic), node.keep, node.wires, tuple(node.dynamic.values()), kind, \
            tuple(presets.names(node.type)), tuple(out.key for out in graph.outputs(name, editor.specs)) if node.type in editor.specs else (), \
            tuple(sorted((k, v) for k, v in editor.typing.problems.items() if k[0] == name and k[1] not in set(self.set_here(node))))

    def set_here(self, node):
        """The properties with a value of their own. What is wrong with those changes while somebody types, so it is shown
        in place. Building the sidebar again would take the field away from under the hand, and letters with it."""
        return [item.name for item in getattr(self.editor.specs.get(node.type), "fields", ()) if item.name not in node.dynamic]

    def build(self, chosen):
        prompt = self.editor.prompt_box
        prompt.setParent(None)  # It outlives the page it was on, with what was typed.
        page = QWidget()
        page.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.body = box(page, vertical=True, gap=9, margin=(14, 13, 14, 16))
        self.updaters, self.fields, self.models = [], {}, []
        if len(chosen) != 1:
            self.whole(len(chosen))
        elif chosen[0] == INTO:
            self.inputs()
        elif chosen[0] == BACK:
            self.results()
        elif self.editor.graph.names[chosen[0]].type not in self.editor.specs:
            self.body.addWidget(label(chosen[0], 16, INK, 700))
            self.body.addWidget(label(self.editor.typing.problems.get((chosen[0], ""), "This node is not there any more."), 13, RED, wrap=True))
        else:
            self.node(chosen[0])
        self.body.addStretch(1)
        # The field that caused this is still handling its click. It may only go when that is over.
        if old := self.scroll.takeWidget():
            old.hide()
            old.deleteLater()
        self.scroll.setWidget(page)
        page.show()

    def section(self, title, *extra):
        self.body.addSpacing(5)
        self.body.addWidget(rule())
        self.body.addLayout(line(caption(title), None, *extra))

    def alter(self, make, key=None):
        """Change the graph. A refusal becomes the message, and the fields go back to what is true."""
        try:
            self.editor.alter(make(self.editor.graph), key=key)
        except (NodeProblem, ValueError) as error:
            self.editor.say(str(error), RED)
            self.shape_shown = None
            QTimer.singleShot(0, self, self.display)

    # A node ----------------------------------------------------------------------------------

    def node(self, name):
        editor, graph, specs = self.editor, self.editor.graph, self.editor.specs
        node, spec = graph.names[name], specs[graph.names[name].type]
        title = label(spec.title, 16, INK, 700, wrap=True)
        more = Button("⋯", None, "link", name="More for this node")
        more.setFixedSize(34, 28)
        more.clicked.connect(lambda: graph_menus.show(self, editor.node_menu(name), more.mapToGlobal(more.rect().bottomLeft())))
        self.body.addLayout(line((title, 1), more))
        if spec.doc:
            self.body.addWidget(label(spec.doc, 12, MUTED, wrap=True))
        own = QLineEdit(name)
        own.setAccessibleName("Name of this node")
        own.setFont(font(13))
        own.setToolTip("What the result is called. Other nodes show it when they are wired to this one.")
        own.editingFinished.connect(lambda: own.text().strip() != name and editor.rename(name, own.text().strip()))
        self.fields["name"] = own
        self.body.addLayout(line(label("Name", 12, MUTED), (own, 1), gap=12))
        if spec.fields:
            self.preset_row(name, spec)
            self.section("Properties")
            for item in spec.fields:
                self.property(name, node, spec, item)
        sockets = [s for s in graph.sockets(name, specs) if not s.property]
        if sockets or spec.several:
            extra = []
            if spec.several:
                count = QSpinBox()
                count.setRange(1 if not spec.inputs else 0, 32)
                count.setValue(len(node.wires) - len(spec.inputs))
                count.setAccessibleName(f"How many {spec.several.name} inputs")
                count.setFixedSize(76, 28)
                count.setFont(font(13))
                count.valueChanged.connect(lambda value: self.alter(lambda g: g.set_count(name, value, specs)))
                self.fields["count"] = count
                extra = [label("How many", 11, MUTED), count]
            self.section("Inputs", *extra)
            for socket in sockets:
                self.wire_row(name, socket)
        everything = graph.sockets(name, specs)
        if everything:
            self.section("Pass through")
            self.body.addWidget(label("A ticked input also comes out of this node, unchanged.", 11, MUTED, wrap=True))
            for socket in everything:
                tick = Tick(socket.key)
                tick.setAccessibleName(f"Pass {socket.key} through")
                tick.setChecked(socket.key in node.keep)
                tick.toggled.connect(lambda on, key=socket.key: self.alter(lambda g: g.pass_on(name, key, on, specs)))
                self.fields["keep " + socket.key] = tick
                self.body.addWidget(tick)
        outs = graph.outputs(name, specs)
        self.section("Outputs")
        for out in outs:
            dot, said = label(GLYPHS["dot"], 8), Elided("", 11, mode=Qt.ElideRight)
            self.body.addLayout(line(dot, label(("↳ " if out.kept else "") + out.key, 12), (said, 1), gap=8))

            def update(out=out, dot=dot, said=said):
                kind = editor.typing.carries.get(Link(name, out.key), out.type)
                said.setText(kind)
                said.paint(tint(kind))
                dot.setStyleSheet(f"background:transparent; color:{tint(kind)}")
            update()
            self.updaters.append(update)
        if not outs:
            self.body.addWidget(label("Nothing leaves this node. The graph ends here.", 12, MUTED, wrap=True))

    def wire_row(self, name, socket):
        """What is wired into an input, and a way to take it out."""
        editor = self.editor
        kind = editor.typing.takes.get((name, socket.key), socket.type)
        problem = editor.typing.problems.get((name, socket.key), "")
        said = f"← {socket.link.box}" + ("" if socket.link.port in ("result", "value") else f" · {socket.link.port}") if socket.link else \
            "may stay empty" if socket.optional else "not connected"
        row = [label(GLYPHS["dot"], 8, tint(kind)), label(socket.label, 12), (Elided(said, 12, "#c9d8ea" if socket.link else MUTED), 1)]
        if socket.link:
            cut = Button("✕", lambda: self.alter(lambda g: g.connect(None, name, socket.key, editor.specs)), "link", name=f"Disconnect {socket.key}")
            cut.setFixedSize(26, 24)
            cut.setStyleSheet("padding:0")
            row.append(cut)
        self.body.addLayout(line(*row, gap=8))
        self.body.addWidget(Elided(kind, 11, tint(kind), mode=Qt.ElideRight))
        if problem:
            self.body.addWidget(label(problem, 11, RED, wrap=True))

    def preset_row(self, name, spec):
        editor = self.editor
        known = presets.names(spec.id)
        pick = Button("Presets", None, name=f"Presets for {spec.title}")
        pick.setText(f"Presets ({len(known)})  {GLYPHS['down']}" if known else f"Presets  {GLYPHS['down']}")
        pick.setFont(font(12, 500))
        pick.setFixedHeight(28)
        pick.clicked.connect(lambda: graph_menus.show(self, editor.preset_menu(name), pick.mapToGlobal(pick.rect().bottomLeft())))
        self.fields["presets"] = pick
        self.body.addLayout(line((pick, 1)))
        self.saver = QLineEdit()
        self.saver.setPlaceholderText("Name for this preset, then Enter")
        self.saver.setAccessibleName("Name for the new preset")
        self.saver.setFont(font(13))
        self.saver.returnPressed.connect(lambda: editor.keep_preset(name, self.saver.text()))
        self.saver.hide()
        self.body.addWidget(self.saver)

    def ask_preset(self):
        self.saver.show()
        self.saver.setFocus()

    # One property ----------------------------------------------------------------------------

    def property(self, name, node, spec, item):
        editor = self.editor
        dynamic = item.name in node.dynamic
        head = label(humane(item.name), 13, INK, 500)
        switch = Segmented([("value", "Value"), ("input", "Input")], humane(item.name))
        switch.setFixedSize(116, 25)
        switch.setToolTip("Set it here, or give it a socket and wire it from another node.")
        for button in switch.buttons.values():
            button.setFont(font(11, 500))
        switch.show_choice("input" if dynamic else "value")
        switch.chosen.connect(lambda key: editor.switch(name, item.name, key == "input"))
        self.fields["switch " + item.name] = switch
        self.body.addSpacing(3)
        self.body.addLayout(line((head, 1), switch))
        if dynamic:
            link = node.dynamic[item.name]
            if link:
                socket = next(s for s in editor.graph.sockets(name, editor.specs) if s.key == item.name)
                self.wire_row(name, socket)
            else:
                self.body.addWidget(label(f"Drag a wire to the square socket {item.name}.", 12, tint(item.socket), wrap=True))
        else:
            widget = self.field(name, spec, item)
            self.fields[item.name] = widget
            widget.setAccessibleName(humane(item.name))
            wrong = label("", 11, RED, wrap=True)
            self.body.addWidget(wrong)

            def update():
                wrong.setText(editor.typing.problems.get((name, item.name), ""))
                wrong.setVisible(bool(wrong.text()))
            update()
            self.updaters.append(update)
        if item.help:
            self.body.addWidget(label(item.help, 11, MUTED, wrap=True))

    def value(self, name, item):
        node = self.editor.graph.names.get(name)
        return node.values.get(item.name, item.default) if node else MISSING

    def field(self, name, spec, item):
        """The widget for one kind of property. It writes on every change and follows undo."""
        read = lambda: self.value(name, item)
        optional = types.optional(item.type) or item.default is None

        def write(value):
            if value != read() or type(value) is not type(read()):
                # Written down even when it is the usual value, so the graph stays the same when that changes.
                self.alter(lambda g: g.set(name, item.name, MISSING if value is None and item.default is None else value, self.editor.specs), key=(name, item.name))

        if item.kind == "choice":
            widget = Choice(item.name)
            widget.setFont(font(13))
            options = list(item.choices)
            widget.fill([(words(option), index) for index, option in enumerate(options)])
            names = [getattr(option, "name", "") for option in options]
            if item.name == "provider" and "NEOPROXY" in names:
                group_providers(widget, names.index("NEOPROXY"))  # Before listening: adding rows moves the choice.
            widget.currentIndexChanged.connect(lambda row: write(options[widget.itemData(row)]))
            follow = lambda: widget.setCurrentIndex(widget.findData(options.index(read())) if read() in options else -1)
        elif item.kind == "bool":
            widget = Tick("Yes")
            widget.toggled.connect(write)
            follow = lambda: widget.setChecked(bool(read()))
        elif item.kind == "int" and not optional:
            widget = QSpinBox()
            widget.setFont(font(13))
            widget.setRange(-2_000_000_000, 2_000_000_000)
            widget.wheelEvent = lambda event: event.ignore()
            widget.valueChanged.connect(write)
            follow = lambda: widget.setValue(int(read()) if read() not in (MISSING, None) else 0)
        elif item.kind in ("int", "float"):
            widget = QLineEdit()
            widget.setFont(font(13))
            if optional:
                widget.setPlaceholderText("not set")

            def number(text):
                try:
                    write(None if not text.strip() and optional else int(text) if item.kind == "int" else float(text.replace(",", ".")))
                    widget.setStyleSheet("")
                except ValueError:
                    widget.setStyleSheet(f"border:1px solid {RED}")
            widget.textEdited.connect(number)
            follow = lambda: widget.setText("" if read() in (None, MISSING) else f"{read():g}" if isinstance(read(), float) else str(read()))
        elif item.kind in ("long", "json"):
            widget = Long(mono=item.kind == "json")
            widget.setPlaceholderText("not set" if optional else "")

            def text():
                said = widget.toPlainText()
                if item.kind == "long":
                    write(None if not said and optional else said)
                    return
                try:
                    write(None if not said.strip() and optional else json.loads(said))
                    widget.setStyleSheet("")
                except ValueError:
                    widget.setStyleSheet(f"border:1px solid {RED}")
            widget.textChanged.connect(text)

            def follow():
                value = read()
                shown = "" if value in (None, MISSING) and item.kind == "long" or value is MISSING or value is None and optional else \
                    value if item.kind == "long" else json.dumps(value, ensure_ascii=False, indent=2)
                if widget.toPlainText() != shown:
                    widget.setPlainText(shown)
        elif item.kind == "type":
            widget = Free(item.name, TYPES, MEANS)

            def kind(said):
                try:
                    write(types.show(types.parse(said)))
                    widget.setStyleSheet("")
                except ValueError:
                    widget.setStyleSheet(f"QComboBox {{border:1px solid {RED}}}")
            widget.currentTextChanged.connect(kind)
            follow = lambda: widget.setEditText("" if read() is MISSING else str(read()))
        elif item.kind == "node":
            own = sorted((s for s in self.editor.specs.values() if s.path is not None and not s.lost), key=lambda s: s.id)
            rest = sorted((s for s in self.editor.specs.values() if s.path is None and s.inputs and not s.early), key=lambda s: s.id)
            widget = Free(item.name, [s.id for s in (*own, *rest)], {s.id: s.doc for s in (*own, *rest)})
            widget.lineEdit().setPlaceholderText("Choose a node")

            def name_node(said):
                write(said.strip())
                given, field = self.editor.specs.get(said.strip()), spec.field("type")
                if given and field:  # Say what comes out as well. It can still be changed.
                    kinds = {"Any" if out.type.startswith("=") else types.show(types.fill(out.type, {})) for out in given.outputs}
                    kind = kinds.pop() if len(kinds) == 1 else "Any"
                    if len(given.outputs) > 1:
                        kind = f"dict[str, {kind}]"
                    self.alter(lambda g: g.set(name, "type", f"list[{kind}]" if str(field.default).startswith("list[") else kind, self.editor.specs),
                               key=(name, item.name))
            widget.currentTextChanged.connect(name_node)
            follow = lambda: widget.setEditText("" if read() in (None, MISSING) else str(read()))
        elif item.kind == "model":
            widget = Free(item.name)
            widget.lineEdit().setPlaceholderText("Choose or type a model")
            widget.currentTextChanged.connect(lambda said: write(said.strip()))
            follow = lambda: widget.setEditText("" if read() in (None, MISSING) else str(read()))
            self.models.append((widget, name))
            self.refill_models()
        else:
            widget = QLineEdit()
            widget.setFont(font(13))
            if optional:
                widget.setPlaceholderText("not set")
            widget.textEdited.connect(lambda said: write(None if not said and optional else said))
            follow = lambda: widget.setText("" if read() in (None, MISSING) else str(read()))

        def update():
            if not self.busy_in(widget):
                widget.blockSignals(True)
                follow()
                widget.blockSignals(False)
                if isinstance(widget, Long):
                    widget.grow()
        update()
        self.updaters.append(update)
        if item.name == "provider" and spec.field("model") is not None:
            browse = Button("Browse models", name="Browse models")
            browse.setFont(font(12, 500))
            browse.setFixedHeight(32)
            browse.clicked.connect(lambda: self.browse(name, browse))
            self.body.addLayout(line((widget, 1), browse))
        elif item.kind == "file":
            find = Button("…", lambda: self.choose_file(widget, write), name=f"Choose the {item.name}")
            find.setFixedSize(36, 32)
            find.setToolTip("Choose a file")
            self.body.addLayout(line((widget, 1), find))
            if spec.id == "load_file":  # Text that is written by hand, such as a prompt.
                name_ = str(read() if read() not in (None, MISSING) else "")
                there = bool(name_) and (self.editor.home_folder / name_).is_file()
                write_ = Button("Edit this file" if there else "Write this file", lambda: self.editor.edit_file(str(read())), name="Edit the text of the file")
                write_.setFont(font(12, 500))
                self.fields["edit " + item.name] = write_
                self.body.addWidget(write_)
        else:
            self.body.addWidget(widget)
        if item.kind == "node":
            inside = Button("Go inside", lambda: self.editor.open_kind(self.editor.specs[read()]), name="Go inside the chosen node")
            inside.setFont(font(12, 500))
            self.body.addWidget(inside)

            def offer():
                given = self.editor.specs.get(str(read()))
                inside.setVisible(given is not None and given.flow is not None)
            offer()
            self.updaters.append(offer)
        return widget

    @staticmethod
    def busy_in(widget):
        focus = QApplication.focusWidget()
        return focus is not None and (focus is widget or widget.isAncestorOf(focus)) and isinstance(widget, (QLineEdit, QPlainTextEdit, QComboBox)) \
            and not isinstance(widget, Choice)

    def choose_file(self, widget, write):
        folder = self.editor.home_folder
        dialog = QFileDialog(self.window(), "Choose a file", str(folder))
        dialog.setOption(QFileDialog.DontUseNativeDialog)
        dialog.setFileMode(QFileDialog.AnyFile)
        dialog.setLabelText(QFileDialog.Accept, "Use this file")
        if dialog.exec():
            path = Path(dialog.selectedFiles()[0])
            name = str(path.relative_to(folder)) if path.is_relative_to(folder) else str(path)
            widget.setText(name)
            write(name)

    def company(self, name):
        """Whose model list a node's provider has, if GRUVE can ask for it."""
        node = self.editor.graph.names.get(name)
        spec = self.editor.specs.get(node.type) if node else None
        field = spec.field("provider") if spec else None
        chosen = node.values.get("provider", field.default) if field else None
        company = next((key for word, key in COMPANY.items() if str(getattr(chosen, "name", "")).startswith(word)), None)
        return company if company in catalog.NAMES else None

    def browse(self, name, beside):
        """Every model the node's provider lists, to pick one or to read the name off."""
        if not (company := self.company(name)):
            self.editor.say("GRUVE cannot ask this provider for its models. Type the model's name.", MUTED)
            return
        self.browsing = name, company
        node = self.editor.graph.names[name]
        chosen = node.values.get("provider", self.editor.specs[node.type].field("provider").default)
        self.browser.fill([entry.id for entry in catalog.models(company)])
        self.browser.open(beside, chosen.name, words(chosen))
        self.lister.ask(company)

    def browsed(self, model):
        name = self.browsing[0]
        if name in self.editor.graph.names:
            self.alter(lambda g: g.set(name, "model", model, self.editor.specs), key=(name, "model"))

    def listed(self, provider, reason, advice):
        self.refill_models()
        if self.browsing and self.browsing[1] == provider:
            entries = [entry.id for entry in catalog.models(provider)]
            self.browser.fill(entries, "" if not reason or entries else f"{reason}. {advice}".strip())

    def refill_models(self):
        """The saved list at once, and a fresh one from the provider when it answers."""
        for widget, name in self.models:
            if company := self.company(name):
                widget.fill([entry.id for entry in catalog.models(company)])
                self.lister.ask(company)

    # The input node and the return node ------------------------------------------------------

    def inputs(self):
        editor, graph = self.editor, self.editor.graph
        self.body.addWidget(label("Input", 16, INK, 700))
        if editor.doc.entry:
            self.body.addWidget(label("What you said, as text. It is the same for every post-processor.", 12, MUTED, wrap=True))
            for item in graph.params:
                self.body.addLayout(line(label(GLYPHS["dot"], 8, tint(item.type)), label(item.name, 13), (label(item.type, 12, tint(item.type)), 1)))
            return
        self.body.addWidget(label("What this node is given. Each is a socket on the node when you use it, or one of its properties.", 12, MUTED, wrap=True))
        for index, item in enumerate(graph.params):
            self.param(index, item)
        add = Button("Add an input", lambda: self.alter(lambda g: g.set_params((*g.params, Param(g.free("value"), "str")))), name="Add an input")
        add.setFont(font(13, 500))
        self.fields["add"] = add
        self.body.addWidget(add)

    def param(self, index, item):
        def put(key=None, **changes):
            from dataclasses import replace
            self.alter(lambda g: g.set_params([replace(p, **changes) if i == index else p for i, p in enumerate(g.params)]), key=key)

        card = QFrame()
        card.setObjectName("item")
        rows = box(card, vertical=True, gap=7, margin=10)
        name = QLineEdit(item.name)
        name.setAccessibleName(f"Name of input {index + 1}")
        name.setFont(font(13))
        name.editingFinished.connect(lambda: name.text().strip() != item.name and put(name=name.text().strip()))
        self.fields[f"param {index}"] = name
        gone = Button("✕", lambda: self.alter(lambda g: g.set_params([p for i, p in enumerate(g.params) if i != index])), "link", name=f"Remove {item.name}")
        gone.setFixedSize(28, 28)
        gone.setStyleSheet("padding:0")
        rows.addLayout(line((name, 1), gone))
        kind = Free(f"Type of {item.name}", TYPES, MEANS)
        bare = types.certain(item.type)
        kind.setEditText(bare)
        empty = types.optional(item.type)

        def retype(said):
            try:
                put(type=types.maybe(types.show(types.parse(said))) if empty else types.show(types.parse(said)))
            except ValueError as error:
                self.editor.say(str(error), RED)
        kind.lineEdit().editingFinished.connect(lambda: kind.currentText() != bare and retype(kind.currentText()))
        kind.activated.connect(lambda _: retype(kind.currentText()))
        self.fields[f"type {index}"] = kind
        rows.addWidget(kind)
        may = Tick("May be missing")
        may.setChecked(empty)
        may.setToolTip("Then it can stay unconnected, and what needs it does not run.")
        may.toggled.connect(lambda on: put(type=types.maybe(bare) if on else bare, default=None if on and item.setting else MISSING))
        self.fields[f"maybe {index}"] = may
        as_property = Tick("A property")
        as_property.setChecked(item.setting)
        as_property.setToolTip("Then it is set in this sidebar when you use the node, and has a value to start with.")
        start = {"str": "", "int": 0, "float": 0.0, "bool": False}
        as_property.toggled.connect(lambda on: put(setting=on, default=(start.get(bare) if item.default is MISSING else item.default) if on
                                                   else None if empty else MISSING))
        self.fields[f"property {index}"] = as_property
        rows.addLayout(line(may, as_property, None, gap=14))
        if item.setting and bare in start:
            first = QLineEdit("" if item.default is None else str(item.default))
            first.setFont(font(13))
            first.setPlaceholderText("Value to start with")
            first.setAccessibleName(f"First value of {item.name}")

            def begin():
                try:
                    said = first.text()
                    put(default=said if bare == "str" else said.strip().casefold() in ("true", "yes", "1") if bare == "bool" else
                        int(said) if bare == "int" else float(said))
                except ValueError:
                    self.editor.say(f"{said} is not a number.", RED)
            first.editingFinished.connect(begin)
            rows.addWidget(first)
        self.body.addWidget(card)

    def results(self):
        editor, graph = self.editor, self.editor.graph
        self.body.addWidget(label("Return", 16, INK, 700))
        self.body.addWidget(label("What you wire in here comes out of the node when you use it. Drop a wire on the node to add an output.",
                                  12, MUTED, wrap=True))
        for index, item in enumerate(graph.results or ()):
            kind = editor.typing.takes.get((BACK, item.name), "Any")
            name = QLineEdit(item.name)
            name.setFont(font(13))
            name.setAccessibleName(f"Name of output {index + 1}")

            def rename(index=index, name=name, old=item.name):
                if name.text().strip() != old:
                    self.alter(lambda g: g.set_results([Result(name.text().strip(), r.link) if i == index else r for i, r in enumerate(g.results)]))
            name.editingFinished.connect(rename)
            self.fields[f"result {index}"] = name
            gone = Button("✕", lambda index=index: self.alter(lambda g: g.set_results([r for i, r in enumerate(g.results) if i != index])), "link",
                          name=f"Remove {item.name}")
            gone.setFixedSize(28, 28)
            gone.setStyleSheet("padding:0")
            self.body.addLayout(line((name, 1), gone))
            said = f"← {item.link.box} · {item.link.port}   {kind}" if item.link else "not connected"
            self.body.addWidget(Elided(said, 11, tint(kind) if item.link else MUTED, mode=Qt.ElideRight))
        add = Button("Add an output", self.editor.add_output, name="Add an output")
        add.setFont(font(13, 500))
        self.fields["add"] = add
        self.body.addWidget(add)

    # The whole graph -------------------------------------------------------------------------

    def whole(self, several):
        editor, graph = self.editor, self.editor.graph
        if several:
            self.body.addWidget(label(f"{several} nodes", 16, INK, 700))
            pack = Button("Make one node of these…", editor.pack, name="Make one node of these")
            pack.setFont(font(13, 500))
            pack.setToolTip("They become a node of your own, with the same wires, in the library.")
            self.fields["pack"] = pack
            self.body.addWidget(pack)
            for title, act in (("Duplicate", editor.duplicate), ("Remove", editor.remove)):
                button = Button(title, act)
                button.setFont(font(13, 500))
                self.body.addWidget(button)
            return
        self.body.addWidget(label(editor.doc.title, 16, INK, 700, wrap=True))
        about = Long(120)
        about.setPlaceholderText("What it does, in a sentence")
        about.setAccessibleName("Description")
        about.setPlainText(graph.doc)

        def describe():
            from dataclasses import replace
            if about.toPlainText() != self.editor.graph.doc:
                self.alter(lambda g: replace(g, doc=about.toPlainText()), key="doc")
        about.textChanged.connect(describe)
        self.fields["doc"] = about
        self.updaters.append(lambda: self.busy_in(about) or about.toPlainText() == self.editor.graph.doc or about.setPlainText(self.editor.graph.doc))
        self.body.addWidget(about)
        if not editor.doc.entry:
            outs = graph.results or ()
            self.body.addWidget(label("It has no outputs yet. Drag Return onto the canvas to give it some." if graph.results is None else
                                      "Gives back " + ", ".join(r.name for r in outs) + ".", 12, MUTED, wrap=True))
            if used := editor.used_in():
                self.body.addWidget(label("Used in " + ", ".join(used) + ". A change here changes those too.", 12, MUTED, wrap=True))
        problems = editor.typing.problems
        self.section("To finish" if problems else "Ready")
        if not problems:
            self.body.addWidget(label("Everything is connected." if graph.boxes else
                                      "Drag a node from the left onto the canvas. Or right-click the canvas and choose one.", 12, MUTED, wrap=True))
        for (name, _), sentence in list(problems.items())[:12]:
            go = Button("", lambda name=name: editor.show_node(name), "row", name=f"{name}: {sentence}")
            words_ = box(go, vertical=True, gap=2, margin=(8, 6, 8, 6))
            title = label(name, 12, INK, 600)
            text = label(sentence, 12, "#ffc1bb", wrap=True)
            for item in (title, text):
                item.setAttribute(Qt.WA_TransparentForMouseEvents)
                words_.addWidget(item)
            go.setMinimumHeight(24 + 19 * (1 + len(sentence) // 34) + 14)
            self.body.addWidget(go)
        if not editor.level.readonly:
            self.section("Generate")
            self.body.addWidget(editor.prompt_box)
            editor.prompt_box.show()
            self.fields["prompt"] = editor.prompt_box.text

    def event(self, event):
        if event.type() == QEvent.KeyPress and event.key() == Qt.Key_Escape:
            self.editor.canvas.setFocus()
            return True
        return super().event(event)


__all__ = ["Properties"]
