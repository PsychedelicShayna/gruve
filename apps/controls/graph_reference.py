"""The Docs tab, jump-to-definition and literal model arguments for the code pane."""
from __future__ import annotations

import ast
from dataclasses import dataclass
import inspect
from pathlib import Path

from PySide6.QtCore import QSize, Signal
from PySide6.QtWidgets import (
    QDialog, QFormLayout, QLineEdit, QListWidget, QListWidgetItem, QPlainTextEdit, QWidget,
)

from ... import post
from ...post.files import bindings
from ...shape.filters import cleanup, source_files
from .theme import Button, Choice, GOLD, MUTED, STYLE, box, caption, font, glyph_icon, label, line, note

# Keep the Python objects here. Go to definition opens the same installed implementation.
ENTRIES = {
    "Value": (post.Value, "from gruve.post import Value",
              "One immutable arrival. Read .text, .data, .ports and .inputs. Return None to emit nothing."),
    "with_text": (post.Value.with_text, "value.with_text('hello')", "Keep the fields and change the text."),
    "with_data": (post.Value.with_data, "value.with_data(words=12)", "Attach named fields for later decisions."),
    "to": (post.Value.to, "value.to('review')", "Return on named outputs. Connect with item['review']."),
    "map": (post.Value.map, "value.map(str.strip)", "Run a function on present text."),
    "bind": (post.Value.bind, "value.bind(process)", "Pass the whole value to a function."),
    "history": (post.Value.history, "tuple(value.history())", "Walk the earlier values, including both sides of a join."),
    "Model": (post.Model, 'Model("openai", "gpt-6-luna", effort="low", tier="priority")',
              "A provider, model and its settings. Double-click a Model call to change literal arguments."),
    "ask": (post.ask, 'await ask(model, value.text or "", instructions=prompt("task.md"))',
            "Generate text with OpenAI, Anthropic or OpenRouter. Uses GRUVE keys."),
    "respond": (post.respond, 'reply = await respond(model, value.text, history=turns, instructions=policy)',
                "Get .text, .id, .usage and .raw. Pass headers= or body= for provider-specific options."),
    "request": (post.request, 'await request(model, body, headers=headers)',
                "Send a native payload. API defaults to the selected provider’s format. Returns a dict."),
    "DecisionModel": (post.DecisionModel, 'DecisionModel("openai", "gpt-6-luna")',
                      "A separate scoring endpoint. Use with score, judge or rank."),
    "rank": (post.rank, 'await rank(JEV, value.text, topics, rubric="Does this continue the topic?")',
             "Score each named candidate independently. Get a dict sorted by decreasing probability."),
    "judge": (post.judge, 'await judge(LUNA_DECISIONS, value.text, questions)',
              "Send a dictionary of named questions. Pass headers= or body= for provider options."),
    "prompt": (post.prompt, 'prompt("../shared.md")', "Read a text file relative to this script."),
    "defer": (post.defer, "defer(review(value))",
              "In async process, start a coroutine that can finish after delivery. Tests wait for its result."),
    "race": (post.race, "await race(first(), second(), timeout=3)",
             "Run calls together. Ignore failed attempts, None and blank text. Set accept= to choose your own rule."),
    "score": (post.score, 'await score(JEV, value.text or "", question="Is this a question?")',
              "Return named probabilities. Your own Python decides how to act on them."),
    "source": (post.source, "said = source()", "Start a graph with the transcript or the parent node's input."),
    "node": (post.node, 'title = node("title.py", said)', "Call a Python function or another graph by relative path."),
    "graph": (post.graph, "process = graph()", "Run all branches. Naming returns limits the run to their dependencies."),
    "paste": (post.paste, "deliver = paste(title)", "Request one ordered paste and pass the value on. A test only displays it."),
    "run": (post.run, "run(process)", "Read stdin and print the result when launched as a Python script."),
    "clean": (cleanup.clean, "from gruve.shape.filters.cleanup import clean", "Existing text cleanup helper."),
    "instructions": (cleanup.instructions, 'instructions(__file__, "../system-prompt.md")',
                     "Read the local prompt, or point an existing cleanup script at a shared one."),
}


GUIDE = "Authoring guide"


class Reference(QWidget):
    """Every public name of gruve.post, with the guide pinned above them. Nothing here edits a file."""
    definition = Signal(str)
    insert = Signal(str)

    def __init__(self):
        super().__init__()
        column = box(self, vertical=True)
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find a function…")
        self.search.setAccessibleName("Search the gruve.post reference")
        self.search.setClearButtonEnabled(True)
        self.search.setFont(font(13))
        self.search.setFixedHeight(30)
        column.addWidget(self.search)
        self.names = QListWidget()
        self.names.setAccessibleName("gruve.post reference")
        self.names.setFont(font(13))
        self.names.setStyleSheet("QListWidget {padding:4px; background:transparent; border:0;}"
                                 "QListWidget::item {padding:0 6px; border-radius:0;}")
        column.addWidget(self.names, 1)
        self.summary = label("", 12, MUTED, wrap=True)
        self.code = QPlainTextEdit()
        self.code.setReadOnly(True)
        self.code.setAccessibleName("Python example")
        self.code.setFont(font(12))
        self.code.setFixedHeight(84)
        self.code.setStyleSheet("QPlainTextEdit{color:#bfead9; background:#111822; padding:5px 7px;}")
        column.addWidget(self.summary)
        column.addWidget(self.code)
        self.use = Button("Insert at cursor", lambda: self.insert.emit(self.code.toPlainText()))
        self.use.setAccessibleName("Insert at cursor")
        self.jump = Button("Definition F12", self.go, name="Definition")
        for button in (self.use, self.jump):
            button.setFont(font(12, 500))
            button.setFixedHeight(30)
            button.setStyleSheet("padding-left:4px; padding-right:4px")
        column.addLayout(line((self.use, 8), (self.jump, 7), gap=8))
        guide = QListWidgetItem(glyph_icon("book", GOLD, 14), GUIDE)
        guide.setToolTip("How to write a post-processor. Opens as a read-only tab.")
        self.names.addItem(guide)
        self.guide = guide
        for name, (obj, snippet, description) in ENTRIES.items():
            item = QListWidgetItem(name)
            item.setToolTip(description)
            self.names.addItem(item)
        self.names.setIconSize(QSize(14, 14))
        for index in range(self.names.count()):  # One row height, as in the file tree, with or without a picture.
            self.names.item(index).setSizeHint(QSize(0, 28))
        self.names.currentTextChanged.connect(self.display)
        self.names.itemActivated.connect(self.go)
        self.names.itemDoubleClicked.connect(self.go)
        self.search.textChanged.connect(self.filter)
        self.reading = False
        self.names.setCurrentRow(1)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.use.setText("Insert at cursor" if self.width() >= 270 else "Insert")

    def read(self, reading):
        """Whether the guide is what is open now. Then there is nothing for Open guide to do."""
        if reading != self.reading:
            self.reading = reading
            if item := self.names.currentItem():
                self.display(item.text())

    def filter(self, text):
        first = None
        self.guide.setHidden(text.casefold() not in GUIDE.casefold())
        for idx, (name, (_, _, info)) in enumerate(ENTRIES.items(), 1):
            match = text.casefold() in (name + " " + info).casefold()
            self.names.item(idx).setHidden(not match)
            if match and first is None:
                first = idx
        self.names.setCurrentRow((-1 if self.guide.isHidden() else 0) if first is None else first)

    def display(self, name):
        if name == GUIDE:
            snippet, info = "", "The rules a post-processor follows, with worked examples. The same text is sent with a Chat request."
        else:
            _, snippet, info = ENTRIES.get(name, (None, "", "No matching definitions."))
        self.summary.setText(info)
        self.code.setPlainText(snippet)
        self.code.setVisible(bool(snippet))
        self.jump.setEnabled(bool(snippet) or name == GUIDE and not self.reading)
        self.jump.setText("Open guide" if name == GUIDE else "Definition F12")
        self.use.setEnabled(bool(snippet))

    def go(self, *_):
        if item := self.names.currentItem():
            self.definition.emit("guide" if item is self.guide else item.text())


def definition(name):
    if name == "guide":
        from ...post.author import GUIDE
        return GUIDE.resolve(), 0
    obj = ENTRIES[name][0]
    return Path(inspect.getfile(obj)).resolve(), inspect.getsourcelines(obj)[1] - 1


@dataclass
class Call:
    start: int
    end: int
    line: int
    options: dict
    legacy: bool
    name: str
    operation: str

    def rewrite(self, text, options):
        changed = {k: v for k, v in options.items() if self.options.get(k) != v}
        if not changed:
            return text
        if self.legacy:
            if "provider" in changed:
                return source_files.switch_provider(text, options)
            return source_files.configure(text, changed)
        provider = options["provider"]
        if (self.operation != "score" and provider in ("openai", "anthropic")
                and not (provider == "anthropic" and options["model"].startswith("claude-haiku-4-5"))):
            source_files.validate_settings(options)
        parts = [repr(provider), repr(options["model"])]
        parts.extend(f"{k}={v!r}" for k, v in options.items() if k in ("effort", "tier", "thinking"))
        expression = self.name + "(" + ", ".join(parts) + ")"
        raw = text.encode()
        return (raw[:self.start] + expression.encode() + raw[self.end:]).decode()


def calls(text):
    """Offer a form only for known literals. Dynamic expressions stay in the editor."""
    if len(text) > 256 * 1024 or "Model" not in text and "clean(" not in text:
        return ()
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return ()
    names = bindings(tree)
    models = {key: value for key, value in names.items() if value in ("Model", "DecisionModel")}
    # Older files passed Model to score. Preserve that form only where it is
    # unambiguous. Typed DecisionModel calls always carry their own role.
    operations = {names.get(expr.func.id) for expr in ast.walk(tree)
                  if isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name)}
    legacy_score = ("score" in operations and not operations.intersection(("respond", "ask", "DecisionModel")))
    offsets = [0]
    for row in text.splitlines(keepends=True):
        offsets.append(offsets[-1] + len(row.encode()))
    results = []
    for call in ast.walk(tree):
        if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Name):
            continue
        name = call.func.id
        operation = "ask"
        if name == "clean" and (options := source_files.model_info(text)):
            legacy = True
        elif name in models:
            args = call.args + [k.value for k in call.keywords]
            if any(not isinstance(a, ast.Constant) or not isinstance(a.value, str) for a in args):
                continue
            try:
                decision = models[name] == "DecisionModel"
                constructor = post.DecisionModel if decision else post.Model
                model = constructor(*(arg.value for arg in call.args),
                                    **{k.arg: k.value.value for k in call.keywords})
            except TypeError:
                continue
            if model.provider not in ("openai", "anthropic", "openrouter"):
                continue
            options = dict(provider=model.provider, model=model.name)
            if decision or legacy_score:
                operation = "score"
            else:
                if any(getattr(model, key) not in allowed for key, allowed in source_files._OPTIONS.items()):
                    continue
                options.update(effort=model.effort, tier=model.tier, thinking=model.thinking)
            legacy = False
        else:
            continue
        results.append(Call(offsets[call.lineno-1] + call.col_offset,
                            offsets[call.end_lineno-1] + call.end_col_offset, call.lineno, options, legacy, name,
                            operation))
    return tuple(sorted(results, key=lambda x: x.start))


def at_cursor(text, row, column):
    lines = text.splitlines(keepends=True)
    index = len(("".join(lines[:row]) + (lines[row][:column] if row < len(lines) else "")).encode())
    return next((c for c in calls(text) if c.start <= index <= c.end), None)


def combo(options):
    widget = Choice("")
    widget.setStyleSheet("QComboBox { background:#1d2735; border:1px solid #374c63; padding:7px 10px; }"
                         "QComboBox:focus { border-color:#79dcbc; }")
    widget.addItems(options)
    return widget


class ModelDialog(QDialog):
    def __init__(self, parent, call):
        super().__init__(parent)
        self.setWindowTitle("GRUVE · Model arguments")
        self.setObjectName("shell")
        self.setStyleSheet(STYLE)
        self.setMinimumWidth(430)
        body = box(self, vertical=True, gap=13, margin=20)
        title = {"ask": "Generate text", "score": "Score a decision"}.get(call.operation, "Edit model")
        body.addLayout(line(label(title, 19, weight=600), None, caption(f"Line {call.line}")))
        form = QFormLayout()
        form.setSpacing(10)
        self.call = call
        choices = {"ask": ["openai", "anthropic", "openrouter"], "score": ["openai", "openrouter"]}
        providers = ["openai", "anthropic"] if call.legacy else choices[call.operation]
        if call.options["provider"] not in providers:
            providers.append(call.options["provider"])
        self.provider = combo(providers)
        self.provider.setCurrentText(call.options["provider"])
        self.model = combo([])
        self.model.setEditable(True)
        self.effort = combo(source_files._OPTIONS["effort"])
        self.tier = combo(source_files._OPTIONS["tier"])
        self.thinking = combo(source_files._OPTIONS["thinking"])
        self.fields = dict(provider=self.provider, model=self.model, effort=self.effort,
                           tier=self.tier, thinking=self.thinking)
        for name, field in self.fields.items():
            title = {"tier": "Service tier", "effort": "Reasoning"}.get(name, name.capitalize())
            field.setAccessibleName(title)
            form.addRow(title, field)
        body.addLayout(form)
        self.form = form
        self.provider.currentTextChanged.connect(self.update_provider)
        self.update_provider()
        for key, value in call.options.items():
            if key in self.fields and isinstance(value, str):
                self.fields[key].setCurrentText(value)
        text = ("Changing providers replaces the model settings, including any environment overrides. "
                "The prompt stays linked." if call.legacy else
                "Changing a setting replaces its Python expression, including any environment override."
                if call.options.get("overrides") else "Updates this call in the draft. Save to change the file.")
        body.addWidget(note(text, GOLD if call.options.get("overrides") else MUTED))
        body.addLayout(line(None, Button("Cancel", self.reject), Button("Update draft", self.accept, "primary")))

    def update_provider(self, *_):
        provider = self.provider.currentText()
        self.model.clear()
        scoring = self.call.operation == "score"
        if scoring:
            catalog = {"openai": [post.LUNA_DECISIONS.name], "openrouter": [post.JEV.name]}
        else:
            catalog = {"openai": [post.LUNA.name, "gpt-6.1-terra"],
                       "anthropic": [post.HAIKU.name] if self.call.legacy else [post.HAIKU.name, "claude-haiku-4-5"],
                       "openrouter": ["openai/gpt-6-luna", "anthropic/claude-haiku-5.5"]}
        self.model.addItems(catalog.get(provider, []))
        self.form.setRowVisible(self.tier, not scoring and provider == "openai")
        self.form.setRowVisible(self.thinking, not scoring and provider == "anthropic")
        self.form.setRowVisible(self.effort, not scoring and provider != "openrouter")
        self.tier.setCurrentText("priority" if provider == "openai" else "default")
        self.effort.setCurrentText("low")

    def options(self):
        return {key: field.currentText().strip() for key, field in self.fields.items()
                if self.form.isRowVisible(field)}
