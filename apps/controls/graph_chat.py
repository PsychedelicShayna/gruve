"""Chat: ask a model to change, clone or explain post-processors, then review what it proposes.

The scope box is the whole contract. "Reads" lists exactly what is sent. "May change" limits
what a reply can touch. A reply never writes a file: accepting it makes unsaved drafts, and
Save writes those.
"""
from __future__ import annotations

from PySide6.QtCore import QEvent, QPoint, QRect, QSize, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QSyntaxHighlighter, QTextCharFormat
from PySide6.QtWidgets import (
    QBoxLayout, QCheckBox, QFrame, QHeaderView, QLayout, QPlainTextEdit, QPushButton, QScrollArea, QSizePolicy,
    QTreeWidget, QTreeWidgetItem, QWidget,
)

from ...post import author
from ...post.files import is_graph
from . import graph_menus as menus
from .graph_authoring import Conversation, Scope
from .graph_code import file_icon
from .graph_files import EDITABLE, rank
from .session import Trial
from .theme import (
    GLYPHS, GOLD, INK, MINT, MUTED, RED, SKY, VIOLET, Button, Choice, Elided, box, caption, font, glyph_icon, label, line,
    rule,
)

WRITERS = {"OpenAI · Luna": author.LUNA, "Anthropic · Haiku": author.HAIKU}
STYLE = """
QFrame#scope, QFrame#composer {background:#151c27; border:1px solid #2c394b; border-radius:8px;}
QFrame#composer QPlainTextEdit {background:transparent; border:0; padding:2px;}
QFrame#mine {background:#243049; border:1px solid #344668; border-radius:8px;}
QFrame#reply {background:#1b2430; border:1px solid #2c394b; border-radius:8px;}
QFrame#card {background:#151c27; border:1px solid #2c394b; border-radius:7px;}
QFrame#chip {background:#1d2634; border:1px solid #38465b; border-radius:5px;}
QFrame#chip QPushButton {background:transparent; border:0; border-radius:4px; padding:0; color:#8f9db1;}
QFrame#chip QPushButton:hover {color:#edeff6; background:#2a3647;}
QPushButton#starter {background:#151c27; border:1px solid #2c394b; border-radius:7px; padding:7px 11px;
    color:#d5deeb; text-align:left;}
QPushButton#starter:hover {background:#1c2734; border-color:#3f5068;}
QPushButton#add {background:transparent; border:1px dashed #4a5a72; border-radius:5px; color:#b8caff; padding:2px 8px;}
QPushButton#add:hover {background:#1f2a37;}
QScrollArea, QWidget#talk {background:transparent; border:0;}
"""


class Flow(QLayout):
    """Chips in rows that wrap, as words do."""

    def __init__(self, gap=5):
        super().__init__()
        self.rows, self.gap = [], gap
        self.setContentsMargins(0, 0, 0, 0)

    def addItem(self, item):
        self.rows.append(item)

    def count(self):
        return len(self.rows)

    def itemAt(self, index):
        return self.rows[index] if 0 <= index < len(self.rows) else None

    def takeAt(self, index):
        return self.rows.pop(index) if 0 <= index < len(self.rows) else None

    def hasHeightForWidth(self):
        return True

    def heightForWidth(self, width):
        return self.place(QRect(0, 0, width, 0), False)

    def setGeometry(self, rect):
        super().setGeometry(rect)
        self.place(rect, True)

    def sizeHint(self):
        return self.minimumSize()

    def minimumSize(self):
        size = QSize(0, 0)
        for item in self.rows:
            size = size.expandedTo(item.minimumSize())
        return size

    def place(self, rect, move):
        x, y, height = rect.x(), rect.y(), 0
        for item in self.rows:
            if item.widget() is not None and item.widget().isHidden():
                continue
            size = item.sizeHint().boundedTo(QSize(max(rect.width(), 40), 10000))
            if x > rect.x() and x + size.width() > rect.right() + 1:
                x, y, height = rect.x(), y + height + self.gap, 0
            if move:
                item.setGeometry(QRect(QPoint(x, y), size))
            x += size.width() + self.gap
            height = max(height, size.height())
        return y + height - rect.y()


class Request(QPlainTextEdit):
    """Enter sends, Shift+Enter adds a line and Esc stops a request that is running."""
    sent = Signal()
    stopped = Signal()

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter) and not event.modifiers() & Qt.ShiftModifier:
            self.sent.emit()
        elif event.key() == Qt.Key_Escape:
            self.stopped.emit()
            event.ignore()
        else:
            super().keyPressEvent(event)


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


class Starter(QPushButton):
    """An example request to click. Its words wrap, so a narrow chat shows all of them."""

    def __init__(self):
        super().__init__()
        self.setObjectName("starter")
        self.setCursor(Qt.PointingHandCursor)
        self.words = label("", 13, "#d5deeb", wrap=True)
        self.words.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.words.setStyleSheet("background:transparent")
        box(self, margin=(11, 7, 11, 7)).addWidget(self.words)
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Fixed)

    def text(self):
        return self.words.text()

    def setText(self, text):
        self.words.setText(text)
        self.setAccessibleName(text)
        self.fit()

    def fit(self):
        self.setFixedHeight(self.words.heightForWidth(max(40, self.width() - 24)) + 16)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.fit()


class Review(QWidget):
    """Read a request before it leaves, or a reply's changes file by file before any is used.

    It takes the right side only. The conversation that led here stays in view on the left.
    """

    def __init__(self, chat):
        super().__init__()
        self.chat = chat
        self.card = self.sending = None
        self.pages, self.outgoing = [], False
        outer = box(self, vertical=True, gap=7)
        self.title = label("", 16, weight=700)
        self.badge = Elided("", 12, MUTED, mode=Qt.ElideRight)
        self.badge.least = 0
        self.back = Button("Back", chat.back, "link", name="Back to chat")
        self.back.setToolTip("Back to the chat   Esc")
        self.reject = Button("Discard", lambda: chat.discard(self.card), "link")
        self.reject.setStyleSheet(f"color:{RED}")  # Red words, as on the reply's own card.
        self.accept = Button("Use as draft", lambda: chat.use(self.card), "primary")
        self.send = Button("Send request", lambda: chat.dispatch(*self.sending), "primary")
        for button in (self.back, self.reject, self.accept, self.send):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        head = line(self.title, (self.badge, 1), self.back, self.reject, self.accept, self.send, gap=10)
        head.setContentsMargins(4, 0, 0, 0)
        top = QWidget()
        top.setLayout(head)
        top.setFixedHeight(38)
        outer.addWidget(top)
        frame = QFrame()
        frame.setObjectName("outline")
        frame.setStyleSheet("""
            QFrame#outline {background:#19212d; border:1px solid #303e51; border-radius:10px;}
            QTreeWidget {background:transparent; border:0; outline:0; padding:0;}
            QTreeWidget::item {padding:5px 0; border:0;}
            QTreeWidget::item:selected {background:#213b39; color:#d6fbee;}
            QTreeWidget::item:hover:!selected {background:#212c3a;}
            QTreeWidget::branch {background:transparent; image:none; border-image:none;}
            QTreeWidget::branch:selected {background:#213b39;}
            QTreeWidget::branch:hover:!selected {background:#212c3a;}
            QTreeWidget::indicator {width:13px; height:13px; border:1px solid #5a6b84; border-radius:3px;
                                    background:#111822;}
            QTreeWidget::indicator:checked {background:#82e6c1; border-color:#82e6c1;}
        """)
        outer.addWidget(frame, 1)
        whole = box(frame, vertical=True, gap=0, margin=1)
        self.explain = label("", 13, wrap=True)
        self.explain.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.explain.setContentsMargins(13, 11, 13, 11)
        whole.addWidget(self.explain)
        self.under = rule()
        whole.addWidget(self.under)
        self.columns = columns = box(gap=0)
        whole.addLayout(columns, 1)
        aside = box(vertical=True, gap=6, margin=(8, 9, 8, 8))
        self.count = label("", 12, MUTED, 600)
        self.count.setContentsMargins(5, 0, 0, 0)
        aside.addWidget(self.count)
        self.files = QTreeWidget()
        self.files.setAccessibleName("Review files")
        self.files.setColumnCount(2)
        self.files.setHeaderHidden(True)
        self.files.header().setStretchLastSection(False)
        self.files.header().setMinimumSectionSize(8)
        self.files.header().setSectionResizeMode(0, QHeaderView.Stretch)
        self.files.header().setSectionResizeMode(1, QHeaderView.ResizeToContents)
        self.files.setRootIsDecorated(False)
        self.files.setIndentation(18)
        self.files.setIconSize(QSize(16, 16))
        self.files.setFont(font(13))
        self.files.setUniformRowHeights(True)
        self.files.setTextElideMode(Qt.ElideMiddle)
        self.files.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.files.setFixedWidth(256)
        self.files.currentItemChanged.connect(self.show_file)
        self.files.itemChanged.connect(self.ticked)
        aside.addWidget(self.files, 1)
        columns.addLayout(aside)
        self.split = split = QFrame()
        split.setFixedWidth(1)
        split.setStyleSheet("background:#303e51")
        columns.addWidget(split)
        right = box(vertical=True, gap=0)
        columns.addLayout(right, 1)
        self.location = Elided("", 12, SKY, 500)
        self.location.least = 0
        self.full = QCheckBox("Whole file")
        self.full.setFont(font(12))
        self.full.toggled.connect(self.show_file)
        bar = line((self.location, 1), self.full)
        bar.setContentsMargins(12, 0, 12, 0)
        strip = QWidget()
        strip.setLayout(bar)
        strip.setFixedHeight(33)
        right.addWidget(strip)
        right.addWidget(rule())
        self.source = QPlainTextEdit()
        self.source.setReadOnly(True)
        self.source.setMinimumSize(110, 90)
        self.source.setAccessibleName("File preview")
        self.source.setFont(font(13))
        self.source.setStyleSheet("QPlainTextEdit {background:#111822; border:0; border-radius:0; padding:8px 10px;}")
        self.diff = Highlight(None)
        right.addWidget(self.source, 1)
        self.warning = label("", 12, GOLD, wrap=True)
        self.warning.setContentsMargins(4, 0, 0, 0)
        outer.addWidget(self.warning)
        for widget in (self.files, self.source):
            widget.installEventFilter(self)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        # Beside a half-width chat in a small window the diff needs the full width, so the list goes above it.
        stacked = self.width() < 560
        self.badge.setVisible(not stacked)  # There the provider would be two letters. It is named on the left.
        if stacked == (self.columns.direction() == QBoxLayout.TopToBottom):
            return
        self.columns.setDirection(QBoxLayout.TopToBottom if stacked else QBoxLayout.LeftToRight)
        self.files.setMinimumSize(0, 0)
        self.files.setMaximumSize(16777215, 16777215)
        self.split.setMinimumSize(0, 0)
        self.split.setMaximumSize(16777215, 16777215)
        if stacked:
            self.files.setFixedHeight(152)
            self.split.setFixedHeight(1)
        else:
            self.files.setFixedWidth(256)
            self.split.setFixedWidth(1)

    def eventFilter(self, watched, event):
        if event.type() == QEvent.KeyPress and event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.confirm()
            return True
        return super().eventFilter(watched, event)

    def confirm(self):
        """Enter takes the step that the highlighted button names."""
        button = self.send if self.outgoing else self.accept
        if button.isVisible() and button.isEnabled():
            button.click()

    def show_request(self, draft, writer):
        self.outgoing, self.card = True, None
        self.sending = (draft,)
        context, instruction, previous = draft.context, draft.instruction, draft.previous
        pages = [(context.name(p), f.text, p) for p, f in context.files.items()]
        words = instruction
        if previous:
            earlier = "\n\n".join(f"Earlier request\n{asked}\n\nEarlier reply\n{reply}" for asked, reply in previous)
            words = f"{earlier}\n\nThis request\n{instruction}"
        pages.append(("Your request", words, None))
        pages.append(("GRUVE guide", author.RULES + author.GUIDE.read_text(encoding="utf-8"), None))
        size = len(context.files)
        self.count.setText(("1 file" if size == 1 else f"{size} files") + " to send")
        self.explain.setText(f"These files, your request and the GRUVE guide go to {WRITERS[writer].model}."
                             + ("" if not previous else " The last exchange goes along." if len(previous) == 1
                                else f" The last {len(previous)} exchanges go along."))
        self.warning.setText("Check the files for private content. This uses your provider key and may incur charges.")
        self.send.setText("Send to " + writer.split(" · ")[0] + "   ↵")
        self.fill("Review request", writer, pages, set())

    def show_changes(self, card):
        self.outgoing, self.card = False, card
        draft, context = card.proposal, card.context
        fresh = {p for p in draft.changes if p not in context.files}
        self.warning.setText("Using this changes your drafts only. Read the Python before you run it. "
                             "Save writes the files.")
        pages = [(context.name(p), text, p) for p, text in draft.changes.items()]
        size = len(draft.changes)
        self.fill(f"Review {'1 file' if size == 1 else f'{size} files'}", card.writer, pages, fresh)
        self.tally()

    def tally(self):
        """What Use as draft would take now. Files outside the request's limit count only when ticked."""
        card = self.card
        if card is None:
            return
        reply, known = card.reply, card.context.files
        chosen = reply.chosen().changes
        new = sum(p not in known for p in chosen)
        files = lambda n: "1 file" if n == 1 else f"{n} files"
        left = len(reply.outside) - len(reply.included)
        self.count.setText((f"{new} new file{'s' if new != 1 else ''}" if new == len(chosen) and new else
                            files(len(chosen)) + " changed" if not new else
                            f"{files(len(chosen) - new)} changed, {new} new")
                           + (f", {left} left out" if left else ""))
        self.accept.setEnabled(bool(chosen) and card.open)
        if card.live is not None and any(p in chosen for p in reply.touches(card.live)):
            self.warning.setText(f"This changes {card.live.name}, which is in use for dictation. "
                                 "Dictation follows it as soon as you save.")

    def ticked(self, item, column):
        path = getattr(item, "path", None)
        if self.card is not None and path in self.card.reply.outside:
            self.card.include(path, item.checkState(0) == Qt.Checked)
            self.tally()

    def fill(self, title, writer, pages, created):
        chat, root = self.chat, self.chat.page.root
        self.pages = pages
        self.full.setChecked(False)
        self.title.setText(title)
        self.badge.setText(writer)
        changes = not self.outgoing and any(path for _, _, path in pages)
        # A request says where it goes. A reply's own words are in the conversation beside this page.
        self.explain.setVisible(self.outgoing)
        self.under.setVisible(self.outgoing)
        self.send.setVisible(self.outgoing)
        self.reject.setVisible(not self.outgoing)
        self.accept.setVisible(changes)
        self.full.setVisible(changes)
        tree = self.files
        tree.blockSignals(True)
        tree.clear()
        groups, first = {}, None
        for index, (name, _, path) in enumerate(pages):
            parent = tree.invisibleRootItem()
            folder = path.parent if path is not None and path.parent != root else None
            if path is None and "" not in groups:  # What goes along with the files of a request.
                groups[""] = self.heading("Also sent", glyph_icon("chat", MUTED, 16))
            if path is None:
                parent = groups[""]
            elif folder is not None:
                if folder not in groups:
                    whole = chat.page.entry_of(folder) is not None or any(
                        is_graph(p) for _, _, p in pages if p is not None and p.parent == folder)
                    groups[folder] = self.heading(str(folder.relative_to(root)),
                                                  glyph_icon("graph" if whole else "folder", VIOLET if whole else GOLD, 16),
                                                  "new" if not self.outgoing and not folder.exists() else "")
                parent = groups[folder]
            row = QTreeWidgetItem(parent, [path.name if path else name])
            row.page, row.path = index, path
            row.setIcon(0, file_icon(path) if path else glyph_icon("prompt", MUTED, 16))
            row.setToolTip(0, name)
            reply = None if self.outgoing or self.card is None else self.card.reply
            if reply is not None and path in reply.outside:
                # Not allowed by the request: named as such, and used only when ticked.
                row.setFlags(row.flags() | Qt.ItemIsUserCheckable)
                row.setCheckState(0, Qt.Checked if path in reply.included else Qt.Unchecked)
                row.setToolTip(0, f"{name}  ·  outside “May change”. Tick it to include it.")
                self.tag(row, "outside", RED)
            elif path in created:
                self.tag(row, "new")
            elif reply is not None:
                self.tag(row, "changed", GOLD)
            first = first or row
        tree.expandAll()
        tree.blockSignals(False)
        tree.setCurrentItem(first)
        self.show_file()
        chat.page.book.setCurrentWidget(self)
        chat.page.show_keys()
        chat.sync()
        tree.setFocus()

    def heading(self, title, icon, tag=""):
        """A folder that the files under it belong to. It groups them and cannot be chosen itself."""
        row = QTreeWidgetItem(self.files, [title])
        row.page = None
        row.setIcon(0, icon)
        row.setFont(0, font(13, 600))
        row.setFlags(Qt.ItemIsEnabled)
        row.setToolTip(0, title)
        if tag:
            self.tag(row, tag)
        return row

    @staticmethod
    def tag(row, words, color=MINT):
        row.setText(1, words + " ")
        row.setFont(1, font(11, 500))
        row.setForeground(1, QColor(color))
        row.setTextAlignment(1, Qt.AlignRight | Qt.AlignVCenter)

    def show_file(self, *_):
        item = self.files.currentItem()
        index = getattr(item, "page", None)
        if index is None or index >= len(self.pages):
            return
        title, source, path = self.pages[index]
        self.location.setText(title)
        self.location.setToolTip(title)
        show_diff = not self.outgoing and path is not None and not self.full.isChecked()
        self.full.setEnabled(path is not None)
        self.diff.setDocument(self.source.document() if show_diff else None)
        if show_diff:
            # The two header lines of a diff only repeat the name that is shown above it.
            lines = self.card.proposal.diff(path).splitlines(True)
            lines = lines[2:] if len(lines) > 1 and lines[0].startswith("---") else lines
            if path not in self.card.context.files:  # All of a new file is new. Its line numbers say nothing.
                lines = [text for text in lines if not text.startswith("@@")]
            source = "".join(lines)
        self.source.setPlainText(source)

    def clear(self):
        self.pages, self.card, self.sending = [], None, None
        self.diff.setDocument(None)
        self.source.clear()
        self.files.clear()
        self.explain.clear()


class Tick(QCheckBox):
    """A tick box whose long path is shortened in the middle, so it never widens the conversation."""

    def __init__(self, text):
        super().__init__(text)
        self.full = text
        self.setFont(font(12))
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Fixed)

    def text(self):
        return self.full

    def minimumSizeHint(self):
        return QSize(60, super().minimumSizeHint().height())

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.setText(self.fontMetrics().elidedText(self.full, Qt.ElideMiddle, max(20, self.width() - 30)))


class Card(QFrame):
    """One reply. With changes it lists each file by folder and offers to use, review or discard them.

    Files that the request did not allow are listed apart and are left out until they are ticked.
    """

    def __init__(self, chat, context, reply, writer, limit=""):
        super().__init__()
        proposal = reply.proposal
        self.chat, self.context, self.reply, self.proposal, self.writer = chat, context, reply, proposal, writer
        self.done = False
        self.setObjectName("reply")
        column = box(self, vertical=True, gap=9, margin=(12, 10, 12, 11))
        words = label(proposal.summary or "No explanation came with this reply.", 13, wrap=True)
        words.setTextInteractionFlags(Qt.TextSelectableByMouse)
        words.setMinimumWidth(1)
        column.addWidget(words)
        self.words = words
        self.state = label("", 12, MUTED, wrap=True)
        self.review = self.take = self.drop = self.busy = None
        self.ticks = {}
        if not proposal.changes:
            self.state.hide()
            column.addWidget(self.state)
            return
        inner = QFrame()
        inner.setObjectName("card")
        column.addWidget(inner)
        rows = box(inner, vertical=True, gap=6, margin=(11, 9, 11, 10))
        page, created = chat.page, proposal.created
        self.live = page.active_path if reply.touches(page.active_path) else None
        folders = {}
        for path in reply.inside:
            folders.setdefault(path.parent, []).append(path)
        self.headings = []
        for folder, paths in folders.items():
            new = folder in created or not folder.exists() and all(p not in context.files for p in paths)
            count = "1 file" if len(paths) == 1 else f"{len(paths)} files"
            name = str(folder.relative_to(page.root)) if folder != page.root else "loose files"
            used = folder == self.live
            # A new folder and a change to a folder that exists are different things. So is the one in use.
            head = label(f"{'New' if new else 'Changes'}  ·  {name}{', in use for dictation' if used else ''}  ·  {count}",
                         12, GOLD if used else MINT if new else INK, 600, wrap=True)
            head.setMinimumWidth(1)
            self.headings.append(head.text())
            rows.addWidget(head)
            for path in paths:
                fresh = path not in context.files
                sign = label("+" if fresh else "~", 13, MINT if fresh else GOLD, 600)
                sign.setFixedWidth(12)
                title = Elided(path.name, 12)
                title.setToolTip(context.name(path))
                rows.addLayout(line(sign, (title, 1), label("new" if fresh else "changed", 12,
                                                             MUTED if fresh else GOLD), gap=8))
        if reply.outside:
            rows.addWidget(rule())
            head = label(f"Outside “May change”  ·  left out unless you tick {'it' if len(reply.outside) == 1 else 'them'}",
                         12, RED, 600, wrap=True)
            head.setMinimumWidth(1)
            head.setToolTip(f"The request allowed: {limit}" if limit else "")
            self.headings.append(head.text())
            rows.addWidget(head)
            for path in reply.outside:
                tick = Tick(context.name(path))
                tick.setToolTip(f"{context.name(path)}\nInclude this file when the proposal is used")
                tick.toggled.connect(lambda on, path=path: self.include(path, on))
                self.ticks[path] = tick
                used = path in reply.touches(page.active_path)  # The one that dictation runs is named as such.
                rows.addLayout(line((tick, 1), label("new" if path not in context.files else
                                                     "changed, in use" if used else "changed", 12,
                                                     MUTED if path not in context.files else GOLD), gap=8))
        rows.addWidget(rule())
        self.take = Button("Use as draft", lambda: chat.use(self), "primary")
        self.review = Button("Review", lambda: chat.review(self), name="Review changes")
        self.drop = Button("Discard", lambda: chat.discard(self), "link")
        self.drop.setStyleSheet(f"color:{RED}")
        self.busy = label("Reviewing  →", 12, SKY, 600)  # While its review is open, the buttons are over there.
        self.busy.setFixedHeight(30)
        self.busy.hide()
        for button in (self.review, self.take, self.drop):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        # The usual next step comes first, and Discard is never beside it.
        buttons = Flow(7)
        for button in (self.take, self.review, self.drop, self.busy):
            buttons.addWidget(button)
        rows.addLayout(buttons)
        column.addWidget(self.state)
        self.refresh()

    @property
    def open(self):
        return bool(self.take) and not self.done

    def include(self, path, wanted):
        """Take a file that broke the limit into what is used, or leave it out again."""
        self.reply.include(path, wanted)
        tick = self.ticks.get(path)
        if tick is not None and tick.isChecked() != wanted:
            tick.blockSignals(True)
            tick.setChecked(wanted)
            tick.blockSignals(False)
        self.refresh()
        self.chat.sync()

    def refresh(self):
        """Say what one click on Use as draft would do now."""
        if not self.take or self.done:
            return
        reply = self.reply
        chosen = reply.chosen().changes
        left = len(reply.outside) - len(reply.included)
        reviewing = self.chat.reader.card is self
        for button in (self.take, self.review, self.drop):
            button.setVisible(not reviewing)
        self.busy.setVisible(reviewing)
        self.take.setEnabled(bool(chosen))
        notes = []
        if self.live is not None and any(p in chosen for p in reply.touches(self.live)):
            notes.append(f"This changes {self.live.name}, which is in use for dictation. "
                         "Dictation follows it as soon as you save.")
        if left:
            notes.append(f"{left} file{'s' if left != 1 else ''} outside “May change” "
                         f"{'is' if left == 1 else 'are'} left out.")
        self.state.setText(" ".join(notes))
        self.state.setStyleSheet(f"background:transparent; color:{GOLD}")
        self.state.setVisible(bool(notes))

    def settle(self, text, color=MUTED, *, keep=False):
        """Say what became of the proposal. Unless kept, it can no longer be used."""
        self.state.setText(text)
        self.state.setStyleSheet(f"background:transparent; color:{color}")
        self.state.show()
        if not keep:
            self.done = True
            for button in (self.review, self.take, self.drop):
                button.setEnabled(False)
                button.show()
            self.busy.hide()
            for tick in self.ticks.values():
                tick.setEnabled(False)
        self.chat.sync()


class Chat(QWidget):
    def __init__(self, page):
        super().__init__()
        self.page = page
        self.task = None
        self.reads, self.touched = [], False
        self.talks, self.cards = Conversation(page.root), []
        self.setStyleSheet(STYLE)
        column = box(self, vertical=True, gap=8)
        self.writer = Choice("Authoring model")
        self.writer.setFont(font(13))
        self.writer.setFixedHeight(30)
        self.writer.fill([(name, name) for name in WRITERS])
        self.fresh = Button("New chat", self.new_chat, "link")
        self.fresh.setFont(font(13, 500))
        column.addLayout(line((self.writer, 1), self.fresh, gap=6))

        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        talk = QWidget()
        talk.setObjectName("talk")
        self.talk = box(talk, vertical=True, gap=9, margin=(0, 0, 6, 0))
        # An empty chat shows what it is for: three requests that explain, clone and create.
        self.empty = QWidget()
        intro = box(self.empty, vertical=True, gap=8)
        intro.addWidget(label("Ask about any of your post-processors", 14, weight=600, wrap=True))
        intro.addWidget(label("A model can explain one, change it, clone it with a twist or write a new one. It reads "
                              "only what “Reads” lists and may touch only what “May change” allows. You review "
                              "every file before it becomes a draft, and nothing is written until you save.",
                              12, MUTED, wrap=True))
        intro.addSpacing(2)
        self.starters = []
        for _ in range(3):
            button = Starter()
            button.clicked.connect(lambda _=False, button=button: self.start(button))
            self.starters.append(button)
            intro.addWidget(button)
        self.talk.addWidget(self.empty)
        self.talk.addStretch(1)
        self.scroll.setWidget(talk)
        column.addWidget(self.scroll, 1)
        # In a short window a proposal's buttons scroll out of sight. They wait here until it is answered.
        self.pinned = QFrame()
        self.pinned.setObjectName("scope")
        self.pin_words = Elided("", 12, INK, 600, mode=Qt.ElideRight)
        self.pin_words.least = 0
        self.pin_take = Button("Use as draft", lambda: self.use(self.newest()), "primary")
        self.pin_review = Button("Review", lambda: self.review(self.newest()), name="Review changes")
        self.pin_drop = Button("Discard", lambda: self.discard(self.newest()), "link")
        self.pin_drop.setStyleSheet(f"color:{RED}")
        for button in (self.pin_take, self.pin_review, self.pin_drop):
            button.setFont(font(12, 600))
            button.setFixedHeight(26)
        bar = line((self.pin_words, 1), self.pin_take, self.pin_review, self.pin_drop, gap=6)
        bar.setContentsMargins(10, 5, 6, 5)
        self.pinned.setLayout(bar)
        self.pinned.hide()
        column.addWidget(self.pinned)

        scope = QFrame()
        scope.setObjectName("scope")
        grid = box(scope, vertical=True, gap=8, margin=(10, 9, 10, 10))
        self.chips = QWidget()
        self.flow = Flow()
        self.chips.setLayout(self.flow)
        self.add = Button("+ Add files…", self.add_menu, "add", name="Add files to read")
        self.add.setFont(font(12, 500))
        self.add.setFixedHeight(26)
        first = caption("Reads")
        first.setFixedWidth(80)
        second = caption("May change")
        second.setFixedWidth(80)
        # In a short window the list is one line that says how much is read, and unfolds to be edited.
        self.unfolded = False
        self.brief = QWidget()
        self.sources = Elided("", 12, INK, mode=Qt.ElideRight)
        self.sources.least = 0
        self.unfold = Button("Edit…", self.toggle_reads, "link", name="Edit what the model reads")
        self.unfold.setFont(font(12, 500))
        self.unfold.setFixedHeight(24)
        short = line((self.sources, 1), self.unfold, gap=6)
        self.brief.setLayout(short)
        self.brief.hide()
        reads = box(vertical=True, gap=5)
        reads.addWidget(self.brief)
        reads.addWidget(self.chips)
        self.pairs = [line(first, gap=8)]
        self.pairs[0].addLayout(reads, 1)
        grid.addLayout(self.pairs[0])
        self.may = Choice("What the reply may change")
        self.may.setFont(font(13))
        self.may.setFixedHeight(30)
        self.limited = False  # Whether a person chose the limit. Until then it follows what is open.
        self.may.activated.connect(lambda _: setattr(self, "limited", True))
        self.pairs.append(line(second, (self.may, 1), gap=8))
        grid.addLayout(self.pairs[1])
        column.addWidget(scope)

        composer = QFrame()
        composer.setObjectName("composer")
        inside = box(composer, vertical=True, gap=4, margin=(9, 7, 7, 7))
        self.input = Request()
        self.input.setAccessibleName("Ask for a change")
        self.input.setPlaceholderText("Ask for a change…")
        self.input.setFont(font(13))
        self.input.setFixedHeight(68)
        self.input.textChanged.connect(self.changed)
        self.input.textChanged.connect(self.fit_input)
        self.input.sent.connect(self.send)
        self.input.stopped.connect(self.stop)
        inside.addWidget(self.input)
        # Exactly what Send would send, and to whom. It is also the way to read all of it first, at any width.
        self.count = Button("", lambda: self.send(preview=True), "link", name="Preview request")
        self.count.setFont(font(12, 500))
        self.count.setFixedHeight(26)
        self.preview = self.count
        self.go = Button("Send   ↵", self.pressed, "primary", name="Send")
        self.cancel = Button("Stop   Esc", self.stop, "danger", name="Stop")
        for button in (self.go, self.cancel):
            button.setFont(font(13, 600))
            button.setFixedHeight(30)
        self.cancel.hide()
        inside.addLayout(line(self.count, None, self.cancel, self.go, gap=6))
        self.writer.currentIndexChanged.connect(lambda _: self.draw_chips())
        column.addWidget(composer)
        self.waiting = label("", 12, SKY, wrap=True)
        self.reader = Review(self)
        page.book.addWidget(self.reader)
        self.set_target()
        self.changed()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        # In a narrow column a label stands above its field and no longer takes room beside it.
        for pair in self.pairs:
            pair.setDirection(QBoxLayout.TopToBottom if self.width() < 400 else QBoxLayout.LeftToRight)
        self.arrange()

    def compact(self):
        """A short window: the conversation needs the room that the list of files and a tall box would take."""
        return self.page.shell.height() < 800

    def arrange(self):
        compact = self.compact()
        self.brief.setVisible(compact)
        self.chips.setVisible(not compact or self.unfolded)
        self.unfold.setText("Done" if self.unfolded else "Edit…")
        self.fit_input()
        self.sync()

    def toggle_reads(self):
        self.unfolded = not self.unfolded
        self.arrange()

    def fit_input(self):
        """The box starts small in a short window and grows with what is typed, up to six lines."""
        lines = max(int(self.input.document().size().height()), 1)
        least = 2 if self.compact() else 3
        self.input.setFixedHeight(min(max(lines, least), 6) * self.input.fontMetrics().lineSpacing() + 14)

    def newest(self):
        """The latest proposal that still waits for an answer."""
        card = self.cards[-1] if self.cards else None
        return card if card is not None and card.open else None

    def previewing(self):
        return hasattr(self, "reader") and self.page.book.currentWidget() is self.reader and self.reader.outgoing

    def pressed(self):
        if self.previewing():
            self.back()
        else:
            self.send()

    def sync(self):
        """Bring the buttons into line with what is open: a preview, a review, or a proposal that waits."""
        if not hasattr(self, "reader"):
            return
        previewing = self.previewing()
        # While the request is read on the right, the one bright Send is the one beside it.
        self.go.setText("Back to editing" if previewing else "Send   ↵")
        self.go.setObjectName("" if previewing else "primary")
        self.go.style().unpolish(self.go)
        self.go.style().polish(self.go)
        for card in self.cards:
            card.refresh()
        card = self.newest()
        waiting = card is not None and self.compact() and self.page.book.currentWidget() is not self.reader
        if waiting:
            size = len(card.reply.chosen().changes)
            self.pin_words.setText(f"{'1 file' if size == 1 else f'{size} files'} proposed")
            self.pin_take.setEnabled(bool(size))
        self.pinned.setVisible(waiting)
        self.changed()

    def start(self, button):
        """A starter fills in the request and the limit that fits it. Sending stays the person's step."""
        self.input.setPlainText(button.text())
        self.limit(button.kind)
        self.input.setFocus()
        self.input.moveCursor(self.input.textCursor().MoveOperation.End)

    def limit(self, kind):
        if self.may.findData(kind) >= 0:
            self.limited = True
            self.may.setCurrentIndex(self.may.findData(kind))

    # Scope ---------------------------------------------------------------------------------------

    def default(self):
        """What a request is about when nobody chose: the open folder, or the open loose file."""
        doc = self.page.doc
        if not doc or doc.readonly or not doc.path.is_relative_to(self.page.root):
            return None
        return self.page.folder_of(doc.path) or doc.path

    def set_target(self):
        """Follow the open post-processor until someone edits the list by hand."""
        if self.task:
            return
        page = self.page
        target = self.default()
        if not self.touched:
            self.reads = [target] if target else []
        self.reads = [p for p in self.reads if p in page.docs or p.exists()]
        folder = page.folder_of(page.doc.path) if page.doc and not page.doc.readonly else None
        node = page.selected_file() if folder else None
        rows = []
        if folder:
            rows.append((f"Only {folder.name}", "folder"))
        if node:
            rows.append(("Only the selected node and its prompt", "node"))
        rows += [("A new post-processor", "new"), ("Nothing, just answer", "none")]
        chosen = self.may.currentData() if self.limited else None
        self.may.fill(rows, chosen if chosen in [key for _, key in rows] else rows[0][1])
        name = target.name if target else ""
        for button, (words, kind) in zip(self.starters, (
                (f"What does {name} do, step by step?" if name else "What can a post-processor do?", "none"),
                (f"Make a copy of {name} that writes for a terminal." if name
                 else "Make one that fixes spelling and nothing else.", "new"),
                ("Make one that turns a dictation into a commit message.", "new"))):
            button.setText(words)
            button.kind = kind
        self.draw_chips()

    def attach(self, paths, *, node=False):
        self.touched = True
        for path in paths:
            if path not in self.reads and not any(path.is_relative_to(p) for p in self.reads if p != path):
                self.reads = [p for p in self.reads if not p.is_relative_to(path)] + [path]
        self.set_target()
        if node:
            self.limit("node")

    def detach(self, path):
        self.touched = True
        self.reads = [p for p in self.reads if p != path]
        self.draw_chips()

    def draw_chips(self):
        page = self.page
        while self.flow.count():
            item = self.flow.takeAt(0)
            if item.widget() is not self.add:
                item.widget().deleteLater()
        self.flow.addWidget(self.add)  # First, so that no number of chips can push it out of sight.
        target, files = self.default(), 0
        for path in self.reads:
            folder = path.is_dir() or (path not in page.docs and not path.suffix)
            inside = [p for p in page.docs if p == path or (folder and p.parent == path)]
            draft = any(page.docs[p].dirty or page.docs[p].pending for p in inside)
            if folder:
                files += len({e.path for e in page.items if e.path.parent == path and e.path.suffix in EDITABLE}
                             | {p for p in inside if p.suffix in EDITABLE})
            else:
                files += 1
            chip = QFrame()
            chip.setObjectName("chip")
            chip.setFixedHeight(26)
            row = box(chip, gap=5, margin=(7, 0, 1, 0))
            picture = label("")
            whole = folder and page.entry_of(path) is not None
            picture.setPixmap((glyph_icon("graph" if whole else "folder", VIOLET if whole else GOLD, 14) if folder
                               else file_icon(path)).pixmap(14, 14))
            name = str(path.relative_to(page.root)) + ("/" if folder else "")
            text = Elided(name, 12)
            text.least = 44
            row.addWidget(picture)
            row.addWidget(text, 1)
            tag = "draft" if draft else "open" if path == target else ""
            if tag:  # Gold is for unsaved work. That something is open is only a remark.
                row.addWidget(label(tag, 11, GOLD if draft else MUTED))
            close = Button(GLYPHS["close"], lambda path=path: self.detach(path), name=f"Stop reading {name}")
            close.setFont(font(11))
            close.setFixedSize(24, 24)
            close.setToolTip(f"Stop reading {name}")
            row.addWidget(close)
            chip.setToolTip(name + ("  ·  unsaved edits are sent as they are in the editor" if draft else ""))
            self.flow.addWidget(chip)
        self.chips.updateGeometry()
        self.files = files
        provider = self.writer.currentText().split(" · ")[0]
        amount = "no files" if not files else "1 file" if files == 1 else f"{files} files"
        self.count.setText(f"Sends {amount} to {provider}…")
        self.count.setToolTip("Read exactly what would be sent: every file under “Reads”, your request and the "
                              f"GRUVE guide go to {WRITERS[self.writer.currentText()].model}. Nothing else does.")
        sources = len(self.reads)
        self.sources.setText(f"{'1 source' if sources == 1 else f'{sources} sources'}, {amount}")
        self.sources.setToolTip(", ".join(str(p.relative_to(page.root)) for p in self.reads))

    def add_menu(self):
        """Folder by folder: the whole folder first, then its files. What is read already has a tick."""
        page = self.page
        groups, loose = {}, []
        read = lambda path: path in self.reads or path.parent in self.reads
        tick = lambda path: GLYPHS["check"] if read(path) else ""
        for entry in sorted(page.items, key=lambda e: (e.path.parent, rank(e.path, e.folder))):
            path = entry.path
            if entry.folder or path.suffix not in EDITABLE or entry.kind in ("Link", "Protected"):
                continue
            if page.drawing_of(path):  # Made from a graph of nodes. A change to it would be lost with the next save there.
                continue
            item = menus.Item(path.name, lambda path=path: self.attach([path]), tick(path), icon=file_icon(path))
            if path.parent == page.root:
                loose.append(item)
            else:
                groups.setdefault(path.parent, []).append((path, item))
        folders = []
        for folder, rows in groups.items():
            # A tick for a folder that is read whole, a dash for one that is read in part.
            mark = GLYPHS["check"] if folder in self.reads else "–" if any(read(path) for path, _ in rows) else " "
            whole = page.entry_of(folder) is not None
            folders.append(menus.Item(f"{mark}  {folder.relative_to(page.root)}", sub=[
                [menus.Item("Whole folder", lambda folder=folder: self.attach([folder]),
                            GLYPHS["check"] if folder in self.reads else "")] if not page.drawing_of(folder) else [],
                [item for _, item in rows]],
                icon=glyph_icon("graph" if whole else "folder", VIOLET if whole else GOLD, 16)))
        page.popup([[menus.Item("Add to what the model reads", header=True), *folders],
                    [menus.Item("Loose files", sub=[loose])] if loose else []],
                   self.add.mapToGlobal(self.add.rect().topLeft()), above=True)

    # Sending -------------------------------------------------------------------------------------

    def changed(self):
        ready = bool(self.input.toPlainText().strip()) and not self.task
        self.go.setEnabled(ready or self.previewing())
        self.count.setEnabled(not self.task)  # What would be sent can be read before a word is typed.

    def scope(self):
        """The chosen limit, tied to what is open and selected right now."""
        page, kind = self.page, self.may.currentData()
        folder = page.folder_of(page.doc.path) if page.doc else None
        if kind == "folder" and folder:
            return Scope("folder", folder)
        if kind == "node" and (node := page.selected_file()):
            return Scope("files", frozenset((node, *page.prompts_of(node))))
        return Scope("new" if kind == "new" else "none")

    def send(self, preview=False):
        if self.task or not (preview or self.input.toPlainText().strip()):
            return
        page = self.page

        def prepare():
            draft = self.talks.prepare(page.docs, self.reads, self.input.toPlainText(), self.scope())
            if preview:
                self.reader.show_request(draft, self.writer.currentText())
            else:
                self.dispatch(draft)
        page.flush(prepare)

    def dispatch(self, draft):
        page = self.page
        try:
            draft.context.check(page.docs)
        except (ValueError, OSError) as error:
            if page.book.currentWidget() is self.reader:
                self.reader.warning.setText(str(error))
            else:
                page.shell.warn(str(error))
            return
        if page.book.currentWidget() is self.reader:
            self.back()
        title, limit = self.writer.currentText(), self.may.currentText()
        writer = WRITERS[title]
        self.task = job = Trial()
        self.say(draft.words)
        self.input.clear()
        self.input.setReadOnly(True)
        for widget in (self.writer, self.may, self.add, self.fresh):
            widget.setEnabled(False)
        self.go.hide()
        self.cancel.show()
        self.waiting.setText(f"{writer.model} is drafting. You can keep editing. A reply is checked against your draft.")
        self.talk.insertWidget(self.talk.count() - 1, self.waiting)
        self.waiting.show()
        self.bottom()
        errors = []

        def done(proposal):
            if not proposal or job.cancelled.is_set():
                return
            card = Card(self, draft.context, self.talks.record(draft, proposal), title, limit)
            self.cards.append(card)
            self.talk.insertWidget(self.talk.count() - 1, card)
            self.sync()
            page.shell.notify("Chat · " + ("Changes ready to review. Nothing is written."
                                           if proposal.changes else "Reply ready"))

        def finished():
            self.task = None
            self.waiting.hide()
            self.input.setReadOnly(False)
            for widget in (self.writer, self.may, self.add, self.fresh):
                widget.setEnabled(True)
            self.cancel.hide()
            self.go.show()
            if job.cancelled.is_set():
                self.remark("Stopped. No file changed.", GOLD)
            elif errors:
                self.remark(errors[0], RED)
                self.input.setPlainText(draft.words)
            self.set_target()
            self.changed()
            self.bottom()

        page.run(lambda: job.run(self.talks.ask, writer, draft), done, failed=errors.append, finally_=finished)

    def stop(self):
        if self.task:
            self.task.cancel()

    # The conversation ----------------------------------------------------------------------------

    def say(self, words):
        self.empty.hide()
        bubble = QFrame()
        bubble.setObjectName("mine")
        text = label(words, 13, wrap=True)
        text.setTextInteractionFlags(Qt.TextSelectableByMouse)
        text.setMinimumWidth(1)
        box(bubble, margin=(11, 8, 11, 9)).addWidget(text)
        row = QWidget()
        box(row, margin=(44, 0, 0, 0)).addWidget(bubble)
        self.talk.insertWidget(self.talk.count() - 1, row)

    def remark(self, words, color=MUTED):
        self.talk.insertWidget(self.talk.count() - 1, label(words, 12, color, wrap=True))

    def bottom(self):
        QTimer.singleShot(30, self, lambda: self.scroll.verticalScrollBar().setValue(
            self.scroll.verticalScrollBar().maximum()))

    def new_chat(self):
        if self.task:
            return
        while self.talk.count() > 2:
            item = self.talk.takeAt(1)
            if item.widget() is self.waiting:
                self.waiting.setParent(None)
            elif item.widget():
                item.widget().deleteLater()
        self.talks.clear()
        self.cards, self.touched, self.limited = [], False, False
        self.empty.show()
        self.set_target()
        self.sync()
        self.input.setFocus()

    # Proposals -----------------------------------------------------------------------------------

    def review(self, card):
        if card is not None:
            self.page.flush(lambda: self.reader.show_changes(card))

    def back(self):
        page = self.page
        self.reader.clear()
        page.show_book()
        page.show_keys()
        self.sync()
        if page.sidebar.current() == "chat":
            self.input.setFocus()

    def discard(self, card):
        if card is None:
            return
        if self.page.book.currentWidget() is self.reader:
            self.back()
        card.settle("Discarded. No file changed.")

    def use(self, card):
        page = self.page
        if card is None or page.busy or not card.open:
            return
        chosen = card.reply.chosen()  # Without the files that broke the request's limit, unless they were ticked.
        if not chosen.changes:
            return
        try:
            chosen.stage(page.docs)
        except (ValueError, OSError) as error:
            if page.book.currentWidget() is self.reader:
                self.reader.warning.setText(str(error))
            else:
                card.settle(str(error), RED, keep=True)
            return
        if page.book.currentWidget() is self.reader:
            self.back()
        count, left = len(chosen.changes), len(card.proposal.changes) - len(chosen.changes)
        card.settle(f"Used as {count} unsaved draft{'s' if count != 1 else ''}. Test them, then Save writes the files."
                    + (f" {left} file{'s' if left != 1 else ''} outside “May change” "
                       f"{'was' if left == 1 else 'were'} left out." if left else ""), MINT)
        page.staged(chosen)
