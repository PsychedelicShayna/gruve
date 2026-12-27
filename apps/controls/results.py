"""Review saved text and release an individual pending paste without stopping the queue."""
from datetime import datetime
from difflib import SequenceMatcher
from html import escape
import re

from PySide6.QtCore import Qt
from PySide6.QtWidgets import QLineEdit, QListWidget, QListWidgetItem, QTextEdit

from .art import Wave
from .theme import Button, GOLD, MINT, MUTED, RED, caption, label, line, note, panel
from .ui import Page
from ...core.engines import ENGINE_LABELS
from ...hear.envelope import checked


def duration(clip):
    if not clip:
        return ""
    seconds = round(clip["ms"] / 1000)
    return f"{seconds // 60:02}:{seconds % 60:02}"


def stamp(when):
    return datetime.fromtimestamp(when).strftime("%d %b  ·  %H:%M")


def single(text, limit=90):
    sample = " ".join(text[:limit * 4].split())
    return sample[:limit-1] + "…" if len(sample) > limit or len(text) > limit * 4 else sample


def changes(raw, result):
    """Escaped rich text for the review pane. Bound the cost of an all-pairs diff."""
    if raw == result:
        return escape(result), 0
    if max(len(raw), len(result)) > 24000:
        return escape(result), None
    before, after = (re.findall(r"\s+|\w+|[^\w\s]", item) for item in (raw, result))
    if max(len(before), len(after)) > 4000:
        return escape(result), None
    count = 0
    pieces = []
    for tag, a, b, c, d in SequenceMatcher(None, before, after).get_opcodes():
        old, new = escape("".join(before[a:b])), escape("".join(after[c:d]))
        if tag == "equal":
            pieces.append(new)
        else:
            count += 1
            if old:
                pieces.append(f'<span style="color:{RED}; text-decoration:line-through">{old}</span>')
            if old and new:
                pieces.append(" ")
            if new:
                pieces.append(f'<span style="color:{GOLD};text-decoration:underline">{new}</span>')
    return "".join(pieces), count


class HistoryPage(Page):
    title = "Dictation history"
    width_hint = 750
    height_hint = 855
    hint = "Saved locally  ·  Up to 100 results  ·  Clearing this list leaves recordings intact."

    def __init__(self, shell, selected=None):
        super().__init__(shell)
        self.selected = selected
        self.rows = {}
        self.initial = self.search = QLineEdit()
        self.search.setPlaceholderText("Search original words, edits, pipelines or models…")
        self.search.setAccessibleName("Search dictations")
        clear = Button("Clear history", self.clear_history, "danger")
        self.body.addLayout(line((self.search, 1), clear))
        self.list = QListWidget()
        self.list.setAccessibleName("Saved dictations")
        self.list.setFixedHeight(218)
        self.list.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.list.setTextElideMode(Qt.ElideRight)
        self.body.addWidget(self.list)
        self.empty = note("Your dictations will appear here after recognition.")
        self.body.addWidget(self.empty)
        self.detail = panel(self.body)
        self.engine = note()
        self.state = label("", 14, MINT)
        self.detail.addLayout(line((self.engine, 1), self.state))
        self.wave = Wave(35)
        self.detail.addWidget(self.wave)
        self.view = {}
        switch = line()
        for name in ("Result", "Original", "Changes"):
            button = Button(name, lambda key=name: self.show_text(key))
            button.setCheckable(True)
            self.view[name] = button
            switch.addWidget(button)
        switch.addStretch()
        self.duration = label("", 14, MUTED)
        switch.addWidget(self.duration)
        self.detail.addLayout(switch)
        self.mode = "Result"
        self.displayed = None
        self.comparison = None
        self.text = QTextEdit()
        self.text.setReadOnly(True)
        self.text.setAccessibleName("Dictation text")
        self.text.setMinimumHeight(208)
        self.detail.addWidget(self.text)
        self.copy_actions = line(Button("Copy original", lambda: self.copy(self.selected, True)),
                            None, Button("Copy result", lambda: self.copy(self.selected), "primary"))
        self.body.addLayout(self.copy_actions)
        self.search.textChanged.connect(self.filter)
        self.list.currentItemChanged.connect(self.select)
        self.list.itemActivated.connect(lambda _: self.copy(self.selected))
        self.session.results.connect(self.load)
        self.load(self.session.entries)
        self.session.read_history()

    def load(self, entries):
        rows = {row["id"]: row for row in entries}
        if rows == self.rows and self.rows:
            return
        self.rows = rows
        self.filter()

    def filter(self, *_):
        search = self.search.text().casefold()
        scroll = self.list.verticalScrollBar()
        position = scroll.value()
        preserve = self.displayed is not None
        self.list.blockSignals(True)
        self.list.clear()
        choice = 0
        for key, row in self.rows.items():
            engine = ENGINE_LABELS.get(row["engine"], row["engine"])
            if search and not any(search in (v or "").casefold() for v in
                                  (row["text"], row["raw"], row["preset"], engine)):
                continue
            item = QListWidgetItem(f"{stamp(row['started'])}      {single(row['text'], 125)}")
            item.setData(Qt.UserRole, key)
            if key == self.selected:
                choice = self.list.count()
            self.list.addItem(item)
        self.list.setCurrentRow(choice)
        if preserve and self.list.currentItem() and self.list.currentItem().data(Qt.UserRole) == self.selected:
            scroll.setValue(position)
        self.list.blockSignals(False)
        self.select(self.list.currentItem())

    def select(self, item, *_):
        self.empty.setText("No matching dictations." if self.rows else "No saved dictations yet.")
        self.empty.setVisible(item is None)
        self.detail.parentWidget().setVisible(item is not None)
        for index in range(self.copy_actions.count()):
            widget = self.copy_actions.itemAt(index).widget()
            if widget:
                widget.setEnabled(item is not None)
        if item is None:
            self.displayed = self.comparison = None
            self.text.clear()
            return
        self.selected = item.data(Qt.UserRole)
        row = self.rows[self.selected]
        self.engine.setText(f"{ENGINE_LABELS.get(row['engine'], row['engine'])}   /   {row['preset'] or 'Raw words'}")
        self.state.setText(row["status"])
        clip = checked(row.get("clip"))
        self.wave.show_peaks(clip["peaks"] if clip else [])
        self.duration.setText(duration(clip))
        self.show_text(self.mode)

    def show_text(self, mode):
        self.mode = mode
        row = self.rows[self.selected]
        content = self.selected, row["raw"], row["text"]
        if self.displayed == (mode, content):
            return
        self.displayed = (mode, content)
        for key, button in self.view.items():
            button.setChecked(key == mode)
        if mode == "Changes":
            def finished(result):
                if self.displayed != ("Changes", content):
                    return
                self.comparison = content, result
                rich, count = result
                if count is None:
                    self.shell.notify("Long dictation. Switch between Original and Result to compare.", GOLD)
                self.text.setHtml('<div style="white-space:pre-wrap">' + rich + '</div>')

            if self.comparison and self.comparison[0] == content:
                finished(self.comparison[1])
            else:
                self.text.setPlainText("Comparing…")
                self.run(lambda: changes(row["raw"], row["text"]), finished)
        else:
            self.text.setPlainText(row["text" if mode == "Result" else "raw"])

    def clear_history(self):
        reviewed = list(self.rows.values())
        if self.confirm("Clear completed dictations?", "This removes the original and edited text of all "
                        "completed entries, including hidden search results. Processing, waiting and new "
                        "results stay. WAV files and the last raw backup stay too."):
            self.session.run(lambda: self.session.history.clear_finished(reviewed),
                             lambda _: self.session.read_history(), change="Clear completed history")


class QueuePage(Page):
    title = "Dictation queue"
    hint = "Pastes follow recording order. Holding a result skips its paste."
    height_hint = 695

    def __init__(self, shell):
        super().__init__(shell)
        self.body.addWidget(label("In recording order", 21, weight=500))
        self.body.addWidget(note("Record again when the mic is free. Recognition and filters can overlap. "
                                 "On X11, paste waits up to 20 seconds while this menu has focus. "
                                 "Return to the original window for delivery or find the result in History."))
        self.empty = note()
        self.body.addWidget(self.empty)
        self.jobs = {}
        self.open_history = Button("View dictation history   ›", lambda: shell.open(HistoryPage))
        self.body.addWidget(self.open_history)
        self.session.changed.connect(self.refresh)
        self.refresh(self.session.data)

    def refresh(self, data):
        jobs = {(item["id"], item["started"]): item for item in data.get("queue", ())}
        self.empty.setVisible(not jobs)
        self.empty.setText("No recordings in the queue." if data else "The service is offline.")
        for key in set(self.jobs) - set(jobs):
            frame = self.jobs.pop(key)[0]
            self.body.removeWidget(frame)
            frame.hide()
            frame.deleteLater()
        for key, item in jobs.items():
            if key not in self.jobs:
                job = panel(self.body)
                frame = job.parentWidget()
                self.body.insertWidget(self.body.indexOf(self.open_history), frame)
                engine = ENGINE_LABELS.get(item["engine"], item["engine"])
                job.addLayout(line(caption(f"Take {key[0]}"), (note(engine), 1),
                                   label(stamp(key[1]), 13, MUTED)))
                state = note("", MINT)
                hold = Button("Keep in history", lambda k=key: self.hold(k))
                job.addLayout(line((state, 1), hold))
                self.jobs[key] = frame, state, hold
            _, state, hold = self.jobs[key]
            phase = item["state"].capitalize()
            if item["pipeline"] != "idle":
                phase += "   ·   " + item["pipeline"]
            if item["history_only"]:
                phase += "   ·   History only"
            state.setText(phase)
            hold.setVisible(item["can_hold"])

    def hold(self, key):
        self.session.command({"command": "hold", "id": key[0], "started": key[1]},
                             lambda _: self.shell.notify("This take won’t paste. Look in History when it finishes."),
                             owner=self, button=self.jobs[key][2], change=f"Hold take {key[0]}")
