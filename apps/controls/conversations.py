"""The conversations of Number One and Epsilon: which one is open, and the way into the others."""
from datetime import datetime, timezone
import os
import shutil

from PySide6.QtCore import QSize, Qt
from PySide6.QtWidgets import QAbstractItemView, QApplication, QFrame, QLineEdit, QListWidget, QListWidgetItem, QWidget

from . import graph_menus
from .theme import Button, Elided, MINT, MUTED, box, caption, chip, label, line, note

ROW = 36
SHOWN = 4
ASSISTANTS = (("number_one", "Number One"), ("epsilon", "Epsilon"))


def moment(text):
    try:
        return datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
    except (TypeError, ValueError):
        return None


def age(text, now=None):
    """How long ago, in the words the command line uses."""
    then = moment(text)
    if then is None:
        return ""
    seconds = int(((now or datetime.now(timezone.utc)) - then).total_seconds())
    if seconds < 60:
        return "just now"
    if seconds < 3600:
        return f"{seconds // 60} min ago"
    if seconds < 172800:
        return f"{seconds // 3600} h ago"
    return f"{seconds // 86400} days ago"


def day(text):
    then = moment(text)
    return then.astimezone().strftime("%-d %b %Y, %H:%M") if then else ""


TERMINALS = ("kitty", "alacritty", "foot")  # Each takes --title and -e.


def terminal(command, title):
    """A terminal that runs one command and stays until Enter, so that a refusal can be read.

    $TERMINAL wins when it names one of the terminals above. Otherwise the first one installed.
    """
    script = command + '; printf "\\nPress Enter to close. "; read -r _'
    chosen = os.path.basename(os.environ.get("TERMINAL", ""))
    names = ([chosen] if chosen in TERMINALS else []) + list(TERMINALS)
    program = next((name for name in names if shutil.which(name)), TERMINALS[0])
    return [program, "--title", title, "-e", "sh", "-c", script]


class Title(QLineEdit):
    """The title of one row while it is being changed. Escape leaves it as it was."""

    def __init__(self, text, done):
        super().__init__(text)
        self.done = done
        self.setAccessibleName("Title of the conversation")

    def finish(self, title):
        done, self.done = self.done, None
        if done:
            done(title)

    def keyPressEvent(self, event):
        # Neither key may reach the list or the window behind: one would open, the other leave.
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.finish(self.text().strip())
        elif event.key() == Qt.Key_Escape:
            self.finish("")
        else:
            super().keyPressEvent(event)

    def focusOutEvent(self, event):
        super().focusOutEvent(event)
        self.finish("")


class Rows(QListWidget):
    def __init__(self, owner):
        super().__init__()
        self.owner = owner
        self.setAccessibleName("Conversations")
        self.setVerticalScrollMode(QAbstractItemView.ScrollPerPixel)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setContextMenuPolicy(Qt.CustomContextMenu)
        self.setStyleSheet("QListWidget {padding:4px;} QListWidget::item {padding:0;}")
        self.customContextMenuRequested.connect(lambda point: self.owner.menu(self.viewport().mapToGlobal(point)))
        self.itemDoubleClicked.connect(lambda _: self.owner.open())

    def keyPressEvent(self, event):
        key = event.key()
        if key in (Qt.Key_Return, Qt.Key_Enter):
            self.owner.open()
        elif key == Qt.Key_F2:
            self.owner.rename()
        elif key == Qt.Key_Menu or (key == Qt.Key_F10 and event.modifiers() & Qt.ShiftModifier):
            self.owner.menu()
        else:
            super().keyPressEvent(event)


class Conversations(QFrame):
    """One row for each conversation, the open one first. Enter opens the chosen row.

    `ask` takes the words for `number-one-codex` and tells the page to send them.
    """

    def __init__(self, page, ask, launch):
        super().__init__()
        self.page, self.ask, self.launch = page, ask, launch
        self.setObjectName("panel")
        self.found = []
        self.running = False
        body = box(self, vertical=True, gap=8, margin=16)
        self.new = Button("New conversation", lambda: self.ask(["fresh"], "A new conversation is open."))
        self.new.setToolTip("Leave this conversation where it is and begin an empty one.")
        body.addLayout(line(caption("Conversations"), None, self.new))
        self.rows = Rows(self)
        body.addWidget(self.rows)
        self.ids = {}
        details = box(vertical=True, gap=3)
        for key, name in ASSISTANTS:
            ident = label("", 14, MUTED)
            ident.setTextInteractionFlags(Qt.TextSelectableByMouse)
            ident.setAccessibleName(f"Session of {name}")
            title = label(name, 14, MUTED)
            title.setFixedWidth(96)
            details.addLayout(line(title, (ident, 1), gap=10))
            self.ids[key] = ident
        self.more = Button("Sessions…", lambda: self.menu(sessions_only=True))
        self.more.setToolTip("The session of each assistant: its ID, and NeoPi in a terminal.")
        foot = line(details, self.more, gap=12)
        foot.setStretch(0, 1)
        foot.setAlignment(self.more, Qt.AlignBottom)
        body.addLayout(foot)
        self.words = note()
        body.addWidget(self.words)
        self.rows.currentRowChanged.connect(lambda _: self.describe())
        self.hide()

    @property
    def chosen(self):
        row = self.rows.currentRow()
        return self.found[row] if 0 <= row < len(self.found) else None

    def present(self, found, running):
        """Show what the service listed. Nothing at all, for a service that cannot list."""
        self.running = running
        self.new.setEnabled(running)
        if found is None:
            self.hide()
            return
        before = self.chosen["id"] if self.chosen else None
        focused = self.rows.hasFocus()
        self.found = found
        self.rows.clear()
        for entry in found:
            item = QListWidgetItem()
            item.setData(Qt.AccessibleTextRole, entry["title"] + (", open" if entry["open"] else ""))
            self.rows.addItem(item)
            self.rows.setItemWidget(item, self.row(entry))
            item.setSizeHint(QSize(0, ROW))
        self.rows.setFixedHeight(ROW * max(1, min(SHOWN, len(found))) + 10)
        ids = [entry["id"] for entry in found]
        opened = next((index for index, entry in enumerate(found) if entry["open"]), 0)
        self.rows.setCurrentRow(ids.index(before) if before in ids else opened)
        self.setVisible(bool(found))
        if focused:
            self.rows.setFocus()
        self.describe()

    def row(self, entry):
        holder = QWidget()
        holder.setAttribute(Qt.WA_TransparentForMouseEvents)
        holder.setStyleSheet("background:transparent")
        dot = label("●" if entry["open"] else "", 11, MINT)
        dot.setFixedWidth(14)
        title = Elided(entry["title"], 15, mode=Qt.ElideRight, weight=500 if entry["open"] else 400)
        state = chip("Open") if entry["open"] else label(age(entry.get("last_used") or entry["began"]), 13, MUTED)
        layout = line(dot, (title, 1), state, gap=8)
        layout.setContentsMargins(10, 0, 10, 0)
        holder.setLayout(layout)
        return holder

    def describe(self):
        entry = self.chosen
        self.more.setEnabled(bool(entry))
        if not entry:
            return
        notes = []
        for key, name in ASSISTANTS:
            session = entry.get(key)
            self.ids[key].setText(session["id"] if session else "No session yet")
            if session and session.get("note") and session["note"] not in notes:
                notes.append(session["note"])
        began = day(entry["began"])
        used = age(entry.get("last_used"))
        text = f"Began {began}." if began else ""
        if used and not entry["open"]:
            text += f" Last used {used}."
        if not self.running:
            text += " Start Number One to open or rename a conversation."
        elif not entry["open"]:
            text += " Enter opens it."
        self.words.setText(" ".join([text.strip(), *notes]).strip())

    def open(self):
        entry = self.chosen
        if not entry:
            return
        if entry["open"]:
            self.page.shell.notify("This conversation is open already.")
            return
        self.ask(["conversations", "open", f"#{entry['id']}"], f"Opened “{entry['title']}”.")

    def rename(self):
        entry, item = self.chosen, self.rows.currentItem()
        if not entry or self.rows.itemWidget(item).__class__ is Title:
            return

        def done(title):
            self.rows.setItemWidget(item, self.row(entry))
            self.rows.setFocus()
            if title and title != entry["title"]:
                self.ask(["conversations", "rename", f"#{entry['id']}", title], f"Renamed to “{title}”.")

        editor = Title(entry["title"] if entry.get("named") else "", done)
        editor.setPlaceholderText(entry["title"])
        self.rows.setItemWidget(item, editor)
        editor.setFocus()
        editor.selectAll()

    def copy(self, text, said):
        QApplication.clipboard().setText(text)
        self.page.shell.notify(said)

    def session_groups(self, entry):
        groups = []
        for key, name in ASSISTANTS:
            session = entry.get(key) or {}
            command, ident, remark = session.get("resume"), session.get("id"), session.get("note") or ""
            copied = f"Copied the command for {name}. {remark}".strip()
            window = f"{name} · {entry['title']}"[:80]
            groups.append([
                graph_menus.Item(name, header=True),
                graph_menus.Item("Open in a terminal", lambda c=command, w=window: self.launch(terminal(c, w)),
                                 enabled=bool(command)),
                graph_menus.Item("Copy terminal command", lambda c=command, s=copied: self.copy(c, s),
                                 enabled=bool(command)),
                graph_menus.Item("Copy session ID", lambda i=ident, n=name: self.copy(i, f"Copied the session ID of {n}."),
                                 enabled=bool(ident)),
            ])
        return groups

    def groups(self, entry, sessions_only=False):
        if sessions_only:
            return self.session_groups(entry)
        return [[graph_menus.Item(entry["title"], name=True)],
                [graph_menus.Item("Open", self.open, key="↵", enabled=self.running and not entry["open"]),
                 graph_menus.Item("Rename…", self.rename, key="F2", enabled=self.running)],
                *self.session_groups(entry)]

    def menu(self, where=None, sessions_only=False):
        entry = self.chosen
        if not entry:
            return None
        if where is None and sessions_only:
            where = self.more.mapToGlobal(self.more.rect().bottomLeft())
        elif where is None:
            where = self.rows.viewport().mapToGlobal(self.rows.visualItemRect(self.rows.currentItem()).bottomLeft())
        return graph_menus.show(self.page, self.groups(entry, sessions_only), where)

