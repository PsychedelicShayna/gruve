"""A scoped authoring request and a file-by-file review in the native Studio."""
from __future__ import annotations

from PySide6.QtCore import Qt
from PySide6.QtGui import QColor, QFontDatabase, QSyntaxHighlighter, QTextCharFormat
from PySide6.QtWidgets import QCheckBox, QFrame, QListWidget, QListWidgetItem, QPlainTextEdit, QSizePolicy, QWidget

from ...post import author, models
from .graph_files import icon
from .session import Trial
from .theme import Button, Choice, GOLD, MINT, MUTED, RED, SKY, box, caption, font, label, line, note, rule

WRITERS = {"OpenAI · Luna": models.LUNA, "Anthropic · Haiku": models.HAIKU}


class Highlight(QSyntaxHighlighter):
    def highlightBlock(self, text):
        if text.startswith(("+++", "---", "@@")):
            color = SKY
        elif text.startswith("+"):
            color = MINT
        elif text.startswith("-"):
            color = RED
        else:
            return
        style = QTextCharFormat()
        style.setForeground(QColor(color))
        self.setFormat(0, len(text.encode("utf-16-le"))//2, style)


class Review(QWidget):
    """Keep changes outside open buffers until the user explicitly takes them."""
    def __init__(self, assist):
        super().__init__()
        self.assist = assist
        outer = box(self, vertical=True, gap=12)
        self.title = label("", 22, weight=600)
        self.badge = label("", 14, SKY)
        outer.addLayout(line(self.title, None, self.badge))
        outer.addWidget(rule())
        self.explain = note("")
        outer.addWidget(self.explain)
        self.index = QFrame()
        self.index.setObjectName("outline")
        self.index.setStyleSheet("""
            QFrame#outline {background:#19212d; border:1px solid #303e51; border-radius:12px;}
            QListWidget {background:transparent; border:0; outline:0;}
            QListWidget::item {padding:8px 5px; border-radius:5px;}
            QListWidget::item:selected {background:#284342; color:#c4f9e5;}
            QListWidget::item:hover {background:#263648;}
        """)
        aside = box(self.index, vertical=True, gap=8, margin=10)
        self.count = label("", 15, MINT, 600)
        aside.addWidget(self.count)
        aside.addWidget(rule())
        self.files = QListWidget()
        self.files.setAccessibleName("Review files")
        self.files.setFont(font(14))
        self.files.setMinimumWidth(100)
        self.files.setTextElideMode(Qt.ElideMiddle)
        self.files.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.files.currentRowChanged.connect(self.show_file)
        aside.addWidget(self.files, 1)
        self.index.setMinimumWidth(196)
        assist.page.left.addWidget(self.index)
        self.location = label("", 15, SKY, 500)
        self.location.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.full = QCheckBox("Full source")
        self.full.toggled.connect(self.show_file)
        outer.addLayout(line((self.location, 1), self.full))
        self.source = QPlainTextEdit()
        self.source.setReadOnly(True)
        self.source.setMinimumSize(110, 90)
        self.source.setAccessibleName("File preview")
        mono = QFontDatabase.systemFont(QFontDatabase.FixedFont)
        mono.setPixelSize(15)
        self.source.setFont(mono)
        self.diff = Highlight(None)
        outer.addWidget(self.source, 1)
        self.warning = note("", GOLD)
        outer.addWidget(self.warning)
        self.back = Button("Back to editor", assist.back)
        self.reject = Button("Discard reply", assist.discard, "danger")
        self.accept = Button("Use as draft", assist.stage, "primary")
        self.send = Button("Send request", assist.send, "primary")
        outer.addLayout(line(self.back, None, self.reject, self.accept, self.send))

    def show_items(self, outgoing):
        a = self.assist
        c = a.context
        self.outgoing = outgoing
        self.full.setChecked(False)
        self.pages = []
        self.title.setText("Review request" if outgoing else "Review changes")
        self.badge.setText(a.writer.currentText())
        self.send.setVisible(outgoing)
        self.reject.setVisible(not outgoing)
        changes = not outgoing and bool(a.proposal.changes)
        self.accept.setVisible(changes)
        self.full.setVisible(changes)
        if outgoing:
            instruction = a.input.toPlainText()
            if a.prior:
                instruction = (f"Last request\n{a.prior[0]}\n\nLast reply\n{a.prior[1]}\n\n"
                               f"This request\n{instruction}")
            self.pages = [(c.name(p), f.text, p) for p, f in c.files.items()]
            self.pages.append(("Your request", instruction, None))
            self.pages.append(("GRUVE guide", author.RULES + author.GUIDE.read_text(encoding="utf-8"), None))
            files = "1 file" if len(c.files) == 1 else f"{len(c.files)} files"
            self.send.setText("Send to " + a.writer.currentText().split(" · ")[0])
            self.count.setText(files + " to send")
            self.explain.setText(f"Share the listed files, your request and the GRUVE guide with "
                                 f"{WRITERS[a.writer.currentText()].name}."
                                 + (" Includes the last exchange." if a.prior else ""))
            self.warning.setText("Check the files for private content. This uses your provider key and may incur charges.")
        else:
            draft = a.proposal
            size = len(draft.changes)
            self.count.setText("1 file changed" if size == 1 else f"{size} files changed")
            self.pages = [(c.name(p), text, p) for p, text in draft.changes.items()]
            self.pages.append(("Full reply", draft.summary, None))
            self.explain.setText(draft.summary[:240] + ("…" if len(draft.summary) > 240 else ""))
            self.warning.setText("Check the Python before running it. Using this draft changes the editor only."
                                 if changes else "No file changes proposed.")
        self.files.clear()
        for title, _, path in self.pages:
            name = path.name if path else title
            if path and not outgoing:
                name = ("Edit   " if path in c.files else "New   ") + name
            kind = "Post-processor" if path and path.name.endswith(".post.py") else (
                "Python" if path and path.suffix == ".py" else "Markdown")
            row = QListWidgetItem(icon(kind), name, self.files)
            row.setToolTip(title)
            if not path:
                row.setForeground(QColor(MUTED))
            elif not outgoing and path not in c.files:
                row.setForeground(QColor(MINT))
        self.files.setCurrentRow(0)
        a.page.left.setCurrentWidget(self.index)
        a.page.book.setCurrentWidget(self)
        self.files.setFocus()

    def show_file(self):
        index = self.files.currentRow()
        if index < 0 or index >= len(self.pages):
            return
        title, source, path = self.pages[index]
        self.location.setText(title)
        self.location.setToolTip(title)
        show_diff = not self.outgoing and path is not None and not self.full.isChecked()
        self.full.setEnabled(path is not None)
        self.diff.setDocument(self.source.document() if show_diff else None)
        self.source.setPlainText(self.assist.proposal.diff(path) if show_diff else source)

    def clear(self):
        self.pages = []
        self.diff.setDocument(None)
        self.source.clear()
        self.files.clear()
        self.explain.clear()


class Assist(QFrame):
    def __init__(self, page):
        super().__init__()
        self.page = page
        self.task = self.proposal = self.context = self.last = None
        self.scope_key = None
        self.setObjectName("assist")
        self.setStyleSheet("""
            QFrame#assist {background:#19212d; border:1px solid #434065; border-radius:10px;}
            QFrame#assist QPlainTextEdit {background:#111822; padding:6px;}
            QFrame#assist QComboBox {padding:4px 8px;}
        """)
        content = box(self, vertical=True, margin=10, gap=6)
        self.scope = Choice("Files to share")
        self.scope.currentIndexChanged.connect(self.update_previous)
        self.writer = Choice("Authoring model")
        self.writer.fill([(name, name) for name in WRITERS])
        self.writer.currentIndexChanged.connect(self.update_previous)
        self.preview = Button("Preview request", self.preview_request, "primary")
        self.review = Button("Review changes", self.review_reply, "primary")
        self.cancel = Button("Stop", self.stop, "danger", name="Stop drafting")
        content.addLayout(line(caption("Assist"), (self.scope, 1), (self.writer, 1),
                               self.preview, self.review, self.cancel))
        self.input = QPlainTextEdit()
        self.input.setAccessibleName("Ask for a change")
        self.input.setPlaceholderText("Ask for a change. Try “Combine the two cleanup steps and keep my prompt.”")
        self.input.setFont(font(15))
        self.input.setMinimumSize(100, 54)
        self.input.textChanged.connect(self.changed)
        content.addWidget(self.input, 1)
        self.message = label("", 13, MUTED)
        self.message.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.previous = QCheckBox("Last request + summary")
        self.previous.hide()
        content.addLayout(line((self.message, 1), self.previous))
        self.reader = Review(self)
        page.book.addWidget(self.reader)
        self.idle()

    def say(self, message, tint=MUTED):
        self.message.setText(message)
        self.message.setToolTip(message)
        self.message.setStyleSheet("background:transparent; color:" + tint)

    def changed(self):
        self.preview.setEnabled(bool(self.input.toPlainText().strip()))

    def set_target(self):
        d, current = self.page.doc, self.page.source.doc
        if not current or not d or self.task or self.proposal:
            return
        key = (d.path, current.path)
        if self.scope_key != key:
            keep = self.scope_key and d.path == self.scope_key[0] and self.scope.currentData()
            self.scope_key = key
            items = [("Only " + current.path.name, False)]
            if d.graph:
                items.append(("Whole graph", True))
            self.scope.fill(items, bool(keep))
            self.update_previous()

    def key(self):
        if not self.scope_key:
            return
        whole = self.scope.currentData()
        return (self.scope_key[0 if whole else 1], whole, self.writer.currentText())

    def update_previous(self):
        enabled = bool(self.last and self.last[0] == self.key())
        self.previous.setVisible(enabled)
        self.previous.setChecked(enabled)

    def idle(self):
        self.task = None
        waiting = self.proposal is not None
        self.input.setReadOnly(waiting)
        self.preview.setVisible(not waiting)
        self.review.setVisible(waiting)
        self.cancel.hide()
        self.scope.setEnabled(not waiting)
        self.writer.setEnabled(not waiting)
        self.previous.setEnabled(not waiting)
        if not waiting:
            self.context = None
            self.payload, self.prior = "", ()
            self.say("You can review the files before sending and inspect changes before using them.")
        self.changed()

    def preview_request(self):
        def prepare():
            self.set_target()
            whole = self.scope.currentData()
            target = self.page.doc if whole else self.page.source.doc
            self.context = author.collect(self.page.root, target, self.page.docs, whole=whole)
            self.prior = self.last[1:] if self.last and self.last[0] == self.key() and self.previous.isChecked() else ()
            self.payload = self.context.payload(self.input.toPlainText(), self.prior)
            self.reader.show_items(True)
        self.page.flush(prepare)

    def back(self):
        self.reader.clear()
        self.page.left.setCurrentWidget(self.page.sidebar)
        self.page.book.setCurrentWidget(self.page.desk)
        self.page.arrange_panes()
        self.input.setFocus()

    def send(self):
        try:
            self.context.check(self.page.docs)
        except (ValueError, OSError) as err:
            self.reader.warning.setText(str(err))
            return
        self.back()
        self.task = job = Trial()
        request, payload = self.context, self.payload
        writer = WRITERS[self.writer.currentText()]
        self.input.setReadOnly(True)
        self.scope.setEnabled(False)
        self.writer.setEnabled(False)
        self.previous.setEnabled(False)
        self.preview.hide()
        self.cancel.show()
        self.say("Drafting… You can keep editing. Changes will be checked against your draft.", SKY)

        def done(proposal):
            if not proposal or job.cancelled.is_set():
                return
            self.proposal = proposal
            self.page.assist_button.setText("Assist •")
            self.say("Reply ready. Review it before changing any files.", MINT)
            self.page.shell.notify("Assist · Reply ready to review")

        def finished():
            self.idle()
            self.set_target()
            if job.cancelled.is_set():
                self.say("Request stopped. Files unchanged.", GOLD)
            elif errors:
                self.say(errors[0], RED)
                self.page.shell.warn(errors[0])

        errors = []
        self.page.run(lambda: job.run(author.generate, writer, request, payload), done,
                      failed=errors.append, finally_=finished)

    def stop(self):
        if self.task:
            self.task.cancel()

    def review_reply(self):
        self.page.flush(lambda: self.reader.show_items(False))

    def discard(self):
        self.back()
        self.proposal = None
        self.page.assist_button.setText("Assist")
        self.idle()
        self.set_target()
        self.update_previous()

    def stage(self):
        page = self.page
        if page.busy:
            return
        try:
            self.proposal.stage(page.docs)
        except (ValueError, OSError) as error:
            self.reader.warning.setText(str(error))
            return
        entry = self.context.entry
        count = len(self.proposal.changes)
        self.last = (self.key(), self.input.toPlainText(), self.proposal.summary)
        self.discard()
        self.input.clear()
        page.draft_key = None
        page.refresh()
        if entry in page.source_paths and page.doc.path != entry:
            page.bench.reset()
            page.display_selection(entry)
        else:
            page.visit(page.docs[entry])
        self.say(f"Staged {count} file{'s' if count != 1 else ''}. Test or refine the draft before saving.", MINT)
        page.shell.notify("Draft ready · No files saved")
