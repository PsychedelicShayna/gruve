"""The Docs tab, jump-to-definition and literal model arguments for the code pane."""
from __future__ import annotations

import ast
from dataclasses import dataclass
import dataclasses
import inspect
from pathlib import Path

from PySide6.QtCore import QSize, Qt, Signal
from PySide6.QtWidgets import (
    QCompleter, QDialog, QFormLayout, QLineEdit, QListWidget, QListWidgetItem, QPlainTextEdit, QWidget,
)

from ... import post
from ...post import calls as written, catalog, endpoints, judges, signature
from ...post.endpoints import Unsupported
from .model_list import Lister, describe
from .theme import Button, Choice, GOLD, MUTED, RED, STYLE, box, caption, font, glyph_icon, label, line, note

# Keep the Python objects here. Go to definition opens the same installed implementation.
ENTRIES = {
    "process": (signature.read, "def process(said: str) -> str:\n    return said.strip()",
                "A node. The parameter is what arrives. Return any type and write it after ->. Studio draws it as the output."),
    "Transcript": (post.Transcript, "def process(said: Transcript) -> Transcript:",
                   "The words with their extras. Read .text, .data and .inputs. Write said: str to get only the words."),
    "with_text": (post.Transcript.with_text, "said.with_text('hello')", "Keep the fields and change the text."),
    "with_data": (post.Transcript.with_data, "said.with_data(words=12)", "Attach named fields for later decisions."),
    "map": (post.Transcript.map, "said.map(str.strip)", "Run a function on present text."),
    "history": (post.Transcript.history, "tuple(said.history())", "Walk the earlier values, including both sides of a join."),
    "dataclass": (dataclasses.dataclass, "@dataclass\nclass Route:\n    roleplay: str | None = None\n    other: str | None = None",
                  "Return a class with fields and the node has one output per field. None sends nothing down that wire."),
    "Conversation": (post.Conversation, 'chat = Conversation(system=prompt("system-prompt.md"))',
                     "The system prompt and the turns, in order. You add every turn yourself."),
    "append_user": (post.Conversation.append_user, 'chat.append_user(said)', "Add what the person said as a user turn. Returns the conversation."),
    "append_assistant": (post.Conversation.append_assistant, "chat.append_assistant(reply.text)",
                         "Add the model's answer, so the next request has it."),
    "append_system": (post.Conversation.append_system, 'chat.append_system("From now on, answer in German.")',
                      "Add an instruction in the middle of the conversation."),
    "lock": (post.lock, 'async with lock("memory.json"):\n    chat = Conversation.load("memory.json")\n    ...\n    chat.save("memory.json")',
             "Keep a file to yourself from loading it until it is saved, when a deferred job and the next dictation both change it."),
    "save": (post.Conversation.save, 'chat.save("memory.json")', "Write the turns to a file in this post-processor's folder."),
    "load": (post.Conversation.load, 'chat = Conversation.load("memory.json", system=prompt("system-prompt.md"))',
             "Read the turns back. A missing file gives an empty conversation."),
    "Turn": (post.Turn, 'chat.append(Turn(Role.USER, "hello", cache=True))', "One turn: a role, the text, and whether to cache up to it."),
    "endpoints": (endpoints, "print(endpoints.OPENAI_RESPONSES)", "Where a request goes. Each constant prints its URL, protocol and who pays."),
    "send": (post.Endpoint.send, 'reply = await endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.LOW)',
             "Send the conversation as it is and get a Reply. A wrong setting is an error before the request."),
    "request": (post.Endpoint.request, 'request = endpoints.ANTHROPIC_MESSAGES.request(chat, model="claude-haiku-5-5")',
                "Build the request without sending it. print(request) shows the address, the headers and the JSON."),
    "Request": (post.Request, 'request.body["speed"] = "fast"\nreply = await request.send()',
                "A request that has not been sent: url, headers, body. Change it, then send() or send_raw()."),
    "check": (post.Endpoint.check, 'endpoints.CODEX_RESPONSES.check(model="gpt-6-luna", tier=Tier.FLEX)',
              "Raise Unsupported, with what to change, when the endpoint or model does not take a setting."),
    "Reply": (post.Reply, "reply.text, reply.usage, reply.seconds, reply.raw, reply.request", "What send returns. reply.turn is the answer as a turn."),
    "Effort": (post.Effort, "effort=Effort.LOW", "How much the model reasons."),
    "Thinking": (post.Thinking, "thinking=Thinking.ADAPTIVE", "Anthropic's thinking setting."),
    "Tier": (post.Tier, "tier=Tier.PRIORITY", "The provider's service tier."),
    "Speed": (post.Speed, "speed=Speed.FAST", "Anthropic's fast mode."),
    "CompletionsEndpoint": (post.CompletionsEndpoint, 'LOCAL = CompletionsEndpoint("LOCAL", "http://localhost:8080/v1/chat/completions")',
                            "A server of your own that speaks Chat Completions. ResponsesEndpoint and MessagesEndpoint work the same way."),
    "judges": (judges, "from gruve.post import judges", "Questions answered with a probability. They need a decision endpoint."),
    "ask": (judges.ask, 'p = await judges.ask(endpoints.OPENAI_DECISIONS, "Is this roleplay?", said.text or "", model="gpt-6-luna")',
            "One yes or no question. The text comes last. Returns a probability from 0 to 1."),
    "ask_all": (judges.ask_all, 'scores = await judges.ask_all(endpoints.OPENAI_DECISIONS, questions, said.text or "", model="gpt-6-luna")',
                "Several named questions in one request. Returns {name: probability}."),
    "pick_one": (judges.pick_one, 'pick = await judges.pick_one(endpoints.OPENAI_DECISIONS, choices, said.text or "", model="gpt-6-luna")',
                 "The most likely of several named choices. pick.name, pick.score and pick.scores."),
    "pick_several": (judges.pick_several, 'picks = await judges.pick_several(endpoints.OPENAI_DECISIONS, choices, said.text or "", model="gpt-6-luna")',
                     "Every choice at or above the threshold."),
    "rank": (judges.rank, 'order = await judges.rank(endpoints.OPENAI_DECISIONS, choices, said.text or "", rubric="Does this continue the topic?", model="gpt-6-luna")',
             "All choices, most likely first."),
    "prompt": (post.prompt, 'prompt("system-prompt.md")', "Read a text file relative to this script."),
    "defer": (post.defer, "defer(review(said))",
              "In async process, start a coroutine that can finish after delivery. Tests wait for its result."),
    "race": (post.race, "await race(first(), second(), timeout=3)",
             "Run calls together. Ignore failed attempts, None and blank text. Set accept= to choose your own rule."),
    "source": (post.source, "said = source()", "Start a graph with the transcript or the parent node's input."),
    "node": (post.node, 'title = node("title.py", said)', "Call a Python function or another graph by relative path."),
    "graph": (post.graph, "process = graph()", "Run all branches. Naming returns limits the run to their dependencies."),
    "paste": (post.paste, "deliver = paste(title)", "Request one ordered paste and pass the value on. A test only displays it."),
    "run": (post.run, "run(process)", "Read stdin and print the result when launched as a Python script."),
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
    return Path(inspect.getfile(obj)).resolve(), max(0, inspect.getsourcelines(obj)[1] - 1)


SETTINGS = ("effort", "thinking", "tier", "cache")


@dataclass
class Call:
    """One written-out request: `endpoints.NAME.send(...)` or `judges.ask(endpoints.NAME, ...)`."""
    start: int
    end: int
    line: int
    options: dict      # endpoint, model, and for send: effort, thinking, tier, cache
    operation: str     # "send" or "judge"
    unread: tuple = () # Settings that are computed in the code. The form leaves them alone.

    @property
    def endpoint(self):
        return ENDPOINTS[self.options["endpoint"]]

    def rewrite(self, text, options):
        """The source with this call changed to what the form says. Unsupported when the endpoint refuses it."""
        name = options["endpoint"]
        if self.operation == "send":
            given = {key: options[key] for key in SETTINGS if options.get(key) is not None}
            ENDPOINTS[name].check(model=options["model"], **given)
        changes = {key: value for key, value in options.items()
                   if key != "endpoint" and key not in self.unread and self.options.get(key) != value}
        if not changes and name == self.options["endpoint"]:
            return text
        tree = ast.parse(text)
        found = next(item for item in written.find(tree) if written.span(text, item.call)[0] == self.start)
        return written.rewrite(text, tree, found, endpoint=name, changes=changes)


ENDPOINTS = {**written.TEXT, **written.DECISIONS}


def calls(text):
    """Offer a form only for a call that is written out. A computed endpoint or model stays in the editor."""
    if len(text) > 256 * 1024 or ".send(" not in text and "judges" not in text:
        return ()
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError, RecursionError):
        return ()
    known, results = written.names(tree), []
    for found in written.find(tree):
        if found.model is None or any(item.arg is None for item in found.call.keywords):
            continue
        options, unread = dict(endpoint=found.endpoint, model=found.model), ()
        if found.kind == "send":
            options.update(written.settings(found, known))
            unread = tuple(key for key in SETTINGS if options[key] is written.UNREAD)
        start, end = written.span(text, found.call)
        results.append(Call(start, end, found.call.lineno, options, found.kind, unread))
    return tuple(results)


def at_cursor(text, row, column):
    lines = text.splitlines(keepends=True)
    index = len(("".join(lines[:row]) + (lines[row][:column] if row < len(lines) else "")).encode())
    return next((c for c in calls(text) if c.start <= index <= c.end), None)


def combo(options=()):
    widget = Choice("")
    widget.setStyleSheet("QComboBox { background:#1d2735; border:1px solid #374c63; padding:7px 10px; }"
                         "QComboBox:focus { border-color:#79dcbc; }")
    widget.addItems(options)
    return widget


def first_model(name, call):
    """The model a newly chosen endpoint starts with: the one in the code when the company is the same."""
    if written.COMPANIES[name] == written.COMPANIES[call.options["endpoint"]]:
        return call.options["model"]
    # OpenRouter has no model of its own to suggest for text. Its decision model is one address.
    return "" if name in ("OPENROUTER_COMPLETIONS", "OPENROUTER_RESPONSES") else ENDPOINTS[name].example


class ModelDialog(QDialog):
    """Change one written-out request: where it goes, the model and the settings of the call."""

    def __init__(self, parent, call):
        super().__init__(parent)
        self.setWindowTitle("GRUVE · Request")
        self.setObjectName("shell")
        self.setStyleSheet(STYLE)
        # Wide enough that the endpoint list shows a whole address.
        self.setMinimumWidth(700)
        body = box(self, vertical=True, gap=13, margin=20)
        self.call = call
        self.scoring = call.operation == "judge"
        title = "Ask a judge" if self.scoring else "Send a conversation"
        body.addLayout(line(label(title, 19, weight=600), None, caption(f"Line {call.line}")))
        form = QFormLayout()
        form.setSpacing(10)
        self.entries, self.when = [], None
        self.lister = Lister(self)
        self.lister.listed.connect(self.show_list)
        # Text endpoints and decision endpoints are never in the same list. A judge cannot use the first kind.
        self.endpoint = combo()
        self.endpoint.fill([(name, name) for name in (written.DECISIONS if self.scoring else written.TEXT)],
                           call.options["endpoint"])
        self.goes = label("", 12, MUTED, wrap=True)
        # A wrapping label asks for the height of its narrowest shape unless it is told its width.
        self.goes.setMinimumWidth(500)
        self.model = combo()
        self.model.setEditable(True)
        self.model.setInsertPolicy(Choice.NoInsert)
        self.model.lineEdit().setPlaceholderText("Choose or type a model")
        # Typing any part of a name narrows the list, so a long list needs no scrolling.
        finder = QCompleter(self.model.model(), self.model)
        finder.setFilterMode(Qt.MatchContains)
        finder.setCaseSensitivity(Qt.CaseInsensitive)
        finder.setCompletionMode(QCompleter.PopupCompletion)
        self.model.setCompleter(finder)
        # Its list is a window of its own, so it is given the look of the other lists here.
        finder.popup().setFont(font(13))
        finder.popup().setStyleSheet(STYLE + "QAbstractItemView { background:#1d2633; color:#eaf1ff; border:1px solid #414f61; }"
                                     "QAbstractItemView::item { padding:6px 10px; }"
                                     "QAbstractItemView::item:selected { background:#315052; color:#cbfff0; }")
        self.effort, self.thinking, self.tier, self.cache = combo(), combo(), combo(), combo()
        self.cache.fill([("Off", False), ("On   ·   cache=True", True)], call.options.get("cache", False))
        self.fields = dict(endpoint=self.endpoint, model=self.model, effort=self.effort,
                           thinking=self.thinking, tier=self.tier, cache=self.cache)
        # The value each setting has now. A change of endpoint or model keeps it when it is still offered.
        self.chosen = {key: call.options.get(key) for key in ("effort", "thinking", "tier")}
        for name, field in self.fields.items():
            title = {"tier": "Service tier", "effort": "Effort", "cache": "Prompt cache"}.get(name, name.capitalize())
            field.setAccessibleName(title)
            form.addRow(title, field)
            if name == "endpoint":
                form.addRow("", self.goes)
        body.addLayout(form)
        self.form = form
        self.told = label("", 12, MUTED, wrap=True)
        body.addWidget(self.told)
        self.problem = label("", 12, RED, wrap=True)
        self.problem.setAccessibleName("Why this cannot be sent")
        self.problem.hide()
        body.addWidget(self.problem)
        for key in ("effort", "thinking", "tier"):
            self.fields[key].currentIndexChanged.connect(lambda _, key=key: self.choose(key))
        self.endpoint.currentIndexChanged.connect(self.update_endpoint)
        self.model.currentTextChanged.connect(self.update_model)
        self.update_endpoint()
        text = "Updates this call in the draft. Save to change the file."
        if call.unread:
            text = (f"{', '.join(call.unread)}= is computed in the code, so it is not shown here and stays as written. "
                    + text)
        body.addWidget(note(text, GOLD if call.unread else MUTED))
        body.addLayout(line(None, Button("Cancel", self.reject), Button("Update draft", self.accept, "primary")))

    def read(self, key):
        """The chosen member of Effort, Thinking or Tier. Qt hands the data back as plain text."""
        data = self.fields[key].currentData()
        return None if data is None else written.SETTINGS[key](data)

    def choose(self, key):
        self.chosen[key] = self.read(key)
        self.problem.hide()

    def target(self):
        return ENDPOINTS[self.endpoint.currentData()]

    def update_endpoint(self, *_):
        name, endpoint = self.endpoint.currentData(), self.target()
        self.goes.setText(str(endpoint))
        self.problem.hide()
        provider = getattr(endpoint, "catalog", "")
        self.entries, self.when = catalog.saved(provider) if provider and not self.scoring else ([], None)
        self.fill(first_model(name, self.call))
        if self.scoring:
            # No provider's list says which models answer Decisions, so none is fetched for them.
            self.told.setText("Providers do not list which models score decisions. Any name can be typed.")
            return
        # The saved list shows at once. This asks the provider for a fresh one in the background.
        asking = bool(provider) and (self.lister.ask(provider) or provider in self.lister.asking)
        self.told.setText(describe(provider, len(self.entries), self.when, asking=asking)
                          if asking or self.entries else "Any name can be typed.")

    def fill(self, name):
        """List the provider's models, newest first, and leave `name` in the field."""
        names = [entry.id for entry in self.entries]
        start = first_model(self.endpoint.currentData(), self.call)
        if start and start not in names:
            names.insert(0, start)
        edit = self.model.lineEdit()
        position = edit.cursorPosition()
        self.model.blockSignals(True)
        self.model.clear()
        self.model.addItems(names)
        for index, entry in enumerate(self.entries, len(names) - len(self.entries)):
            self.model.setItemData(index, entry.name, Qt.ToolTipRole)
        self.model.setCurrentIndex(self.model.findText(name, Qt.MatchExactly | Qt.MatchCaseSensitive))
        self.model.setEditText(name)
        edit.setCursorPosition(min(position, len(name)) if edit.hasFocus() else 0)
        self.model.blockSignals(False)
        self.update_model()

    def show_list(self, provider, reason, advice):
        """A fresh list arrived, or could not. What was typed or chosen stays."""
        if self.scoring or provider != self.target().catalog:
            return
        self.entries, self.when = catalog.saved(provider)
        self.fill(self.model.currentText())
        self.told.setText(describe(provider, len(self.entries), self.when, reason=reason, advice=advice))

    def update_model(self, *_):
        """Offer what this endpoint takes, narrowed to what the provider's list says the model takes."""
        endpoint = self.target()
        entry = None if self.scoring else catalog.match(self.entries, self.model.currentText().strip())
        listed = dict(effort=getattr(entry, "efforts", None), thinking=getattr(entry, "thinking", None), tier=None)
        self.problem.hide()
        for key in ("effort", "thinking", "tier"):
            allowed = endpoint.takes(key)  # A decision endpoint takes none of them.
            offered = [item for item in allowed if listed[key] is None or item.value in listed[key]]
            # Not set writes nothing, and the provider then uses its own default.
            self.fields[key].fill([("Not set", None), *((item.name, item.value) for item in offered)],
                                  getattr(self.chosen[key], "value", None))
            self.form.setRowVisible(self.fields[key], not self.scoring and bool(offered) and key not in self.call.unread)
        self.form.setRowVisible(self.cache, not self.scoring and "cache" not in self.call.unread)

    def options(self):
        """What the form says. A setting is None when it is not set or this endpoint does not take it."""
        result = dict(endpoint=self.endpoint.currentData(), model=self.model.currentText().strip())
        if self.scoring:
            return result
        for key in SETTINGS:
            if key not in self.call.unread:
                if not self.form.isRowVisible(self.fields[key]):
                    result[key] = False if key == "cache" else None
                else:
                    result[key] = bool(self.cache.currentData()) if key == "cache" else self.read(key)
        return result

    def accept(self):
        """Close only when the endpoint takes these settings. Otherwise say what to change."""
        try:
            if not self.model.currentText().strip():
                raise Unsupported("Enter a model name.")
            self.check()
        except Unsupported as error:
            self.problem.setText(str(error))
            self.problem.show()
            return
        super().accept()

    def check(self):
        options = self.options()
        if not self.scoring:
            given = {key: options[key] for key in SETTINGS if options.get(key) is not None}
            self.target().check(model=options["model"], **given)
