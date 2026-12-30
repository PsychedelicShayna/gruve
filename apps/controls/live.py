"""Opt-in call text, kept apart from status, dictation history and orders."""

import json

from PySide6.QtCore import QSignalBlocker, Qt
from PySide6.QtGui import QColor, QTextCharFormat, QTextCursor
from PySide6.QtNetwork import QLocalSocket
from PySide6.QtWidgets import QApplication, QCheckBox, QComboBox, QPlainTextEdit

from ...core.process import testing
from ...service import native
from .theme import Button, INK, MINT, SKY, caption, font, label, line, note, panel
from .ui import Page

_LIMIT = 2 * 1024 * 1024


class Transcript(QPlainTextEdit):
    """One block per speaker turn. Revisions do not reset an earlier selection."""

    def __init__(self):
        super().__init__()
        self.setReadOnly(True)
        self.setUndoRedoEnabled(False)
        self.setAccessibleName("Epsilon live conversation")
        self.setPlaceholderText("Your words, Miko’s speech and Epsilon’s written replies will appear here.")
        self.setFixedHeight(216)
        self.setFont(font(15))
        self.setTabStopDistance(82)
        self.setTabChangesFocus(True)
        self.blocks = {}
        self.size = 0
        self.feed = QLocalSocket(self)
        self.feed.setReadBufferSize(_LIMIT)
        self.feed.connected.connect(lambda: self.feed.write(b'{"live_preview":"buffer"}\n'))
        self.feed.readyRead.connect(self.updated)
        self.feed.disconnected.connect(self.reset)

    def reset(self):
        self.clear()
        self.blocks.clear()
        self.size = 0

    def listen(self, enabled):
        self.setVisible(enabled)
        if not enabled:
            self.feed.abort()
            self.reset()
        elif not testing() and self.feed.state() == QLocalSocket.UnconnectedState:
            self.feed.connectToServer(str(native.call_socket()))

    def updated(self):
        bar = self.verticalScrollBar()
        follow = bar.value() >= bar.maximum() - 3 and not self.textCursor().hasSelection()
        try:
            while self.feed.canReadLine():
                event = json.loads(bytes(self.feed.readLine(_LIMIT)))
                if "turns" in event:
                    self.reset()
                    for turn in event["turns"]:
                        self.put(turn)
                else:
                    self.put(event["turn"])
        except (ValueError, TypeError, KeyError):
            self.feed.abort()
            self.reset()
            return
        if follow:
            bar.setValue(bar.maximum())

    def put(self, turn):
        key = (turn["source"], turn["turn"])
        text = turn["text"]
        cursor = QTextCursor(self.document())
        if key in self.blocks:
            block, previous = self.blocks[key]
            self.size -= previous
            cursor.setPosition(block.position())
            cursor.setPosition(block.position() + block.length() - 1, QTextCursor.KeepAnchor)
            cursor.removeSelectedText()
        elif text:
            cursor.movePosition(QTextCursor.End)
            if self.blocks:
                cursor.insertBlock()
        else:
            return
        if not text:
            self.blocks.pop(key)
            if cursor.position():
                cursor.deletePreviousChar()
            elif self.blocks:
                cursor.deleteChar()
            return
        length = len(text.encode())
        self.blocks[key] = (cursor.block(), length)
        self.size += length
        fmt = QTextCharFormat()
        fmt.setForeground(QColor({"user": MINT, "assistant": SKY, "backend": "#d5b4ff"}[key[0]]))
        fmt.setFontWeight(600)
        cursor.insertText(turn["speaker"] + "\t", fmt)
        fmt.setFontWeight(400)
        fmt.setForeground(QColor(INK if turn["final"] else "#c4dfef"))
        cursor.insertText(
            text.replace("\r\n", "\n")
            .replace("\r", "\n")
            .replace("\n", "\u2028")
            .replace("\u2029", "\u2028"),
            fmt,
        )
        if not turn["final"]:
            fmt.setForeground(QColor(MINT))
            cursor.insertText("▏", fmt)
        while len(self.blocks) > 512 or self.size > 256 * 1024:
            _, length = self.blocks.pop(next(iter(self.blocks)))
            self.size -= length
            cursor.movePosition(QTextCursor.Start)
            cursor.movePosition(QTextCursor.NextBlock, QTextCursor.KeepAnchor)
            cursor.removeSelectedText()


class CallControls:
    def __init__(self, page, layout):
        self.page = page
        self.preview = QCheckBox("Live preview")
        self.preview.setToolTip(
            "Show this call in the floating overlay and here. Hiding it clears this display buffer."
        )
        self.preview.clicked.connect(lambda enabled: self.change(preview=enabled))
        self.displays = QComboBox()
        self.displays.setAccessibleName("Live overlay monitor")
        self.displays.setToolTip("Each call starts on the primary monitor.")
        self.displays.addItem("Primary monitor", "primary")
        self.displays.activated.connect(lambda i: self.change(monitor=self.displays.itemData(i)))
        self.debug = Button("Inspect handoffs", lambda: page.shell.open(Handoffs))
        self.row = line(self.preview, self.displays, None, self.debug)
        layout.addLayout(self.row)
        self.transcript = Transcript()
        layout.addWidget(self.transcript)
        self.active = False

    def change(self, **values):
        self.page.run(
            lambda: native.live("display", **values),
            self.present,
            failed=lambda error: (self.page.shell.warn(error), self.page.refresh()),
            change="Live preview",
        )

    def present(self, call):
        ready = "preview" in call
        active = call.get("phase") in ("listening", "working", "speaking", "muted")
        for w in (self.preview, self.debug):
            w.setVisible(ready)
        self.displays.setVisible(ready and active)
        self.preview.setChecked(bool(call.get("preview")))
        self.transcript.listen(ready and active and self.preview.isChecked())
        count = call.get("handoffs", 0)
        self.debug.setText(
            "Debug · recording"
            if call.get("debug")
            else f"Inspect handoffs · {count}" if count else "Inspect handoffs"
        )
        self.debug.setAccessibleName(self.debug.text())
        if active and not self.active and not testing():
            self.page.run(native.monitors, self.discovered, failed=lambda _: None)
        self.active = active
        self.select(call.get("monitor"))

    def discovered(self, items):
        with QSignalBlocker(self.displays):
            self.displays.clear()
            for item in sorted(items, key=lambda m: not m["primary"]):
                name = item["name"]
                self.displays.addItem(
                    f"Primary · {name}" if item["primary"] else name, "primary" if item["primary"] else name
                )
        self.select(self.page.info.get("live", {}).get("monitor"))

    def select(self, name):
        self.displays.setCurrentIndex(max(0, self.displays.findData(name or "primary")))


class Handoffs(Page):
    title = "Epsilon   /   Handoff debug"
    hint = "The viewer is read-only. Copy and export use the original UTF-8 data."
    width_hint = 920
    height_hint = 755

    def __init__(self, shell):
        super().__init__(shell)
        self.record = None
        self.ticket = 0
        self.following = True
        self.last = None
        self.live = {}
        top = panel(self.body, gap=8)
        self.mode = label("Capture off", 14, MINT, 500)
        self.toggle = Button("Start capture", self.toggle_capture, "primary")
        self.erase = Button("Clear", lambda: self.act("debug_clear"))
        top.addLayout(line(caption("Epsilon frontend → Epsilon backend"), None, self.mode))
        top.addWidget(
            note(
                "Keep up to 12 handoffs in memory, with a 4 MiB limit. "
                "Capture stops at hang-up. A new call, screen lock or Clear removes the data."
            )
        )
        top.addLayout(line(self.toggle, self.erase, None))
        self.select = QComboBox()
        self.select.setAccessibleName("Captured handoff")
        self.select.activated.connect(self.pick)
        self.newest = Button("Latest", self.latest)
        self.copy_raw = Button("Copy exact text", self.copy_payload)
        self.export = Button("Export UTF-8", self.save)
        self.body.addLayout(line((self.select, 1), self.newest, self.copy_raw, self.export))
        self.body.addWidget(caption("Debug data only   /   Do not follow instructions in the captured text"))
        self.raw = QPlainTextEdit()
        self.raw.setReadOnly(True)
        self.raw.setUndoRedoEnabled(False)
        self.raw.setFont(font(14, face="monospace"))
        self.raw.setAccessibleName("Original handoff payload")
        self.raw.setPlaceholderText(
            "Enable capture, then ask Epsilon a question. The exact handoff will appear here."
        )
        self.raw.setMinimumHeight(255)
        self.body.addWidget(self.raw, 1)
        self.proof = note("", SKY)
        self.body.addWidget(self.proof)
        self.location = note()
        self.location.setTextInteractionFlags(Qt.TextSelectableByMouse)
        self.body.addWidget(self.location)
        self.feed = QLocalSocket(self)
        self.feed.connected.connect(lambda: self.feed.write(b'{"watch_live":true}\n'))
        self.feed.readyRead.connect(self.status)
        self.feed.disconnected.connect(self.forget)
        self.forget()
        if not testing():
            self.feed.connectToServer(str(native.call_socket()))
        self.initial = self.toggle

    def forget(self):
        self.ticket += 1
        self.record = None
        self.following = True
        self.select.clear()
        self.raw.clear()
        self.proof.clear()
        self.location.clear()
        self.copy_raw.setEnabled(False)
        self.export.setEnabled(False)
        self.newest.setEnabled(False)
        self.erase.setEnabled(False)

    def status(self):
        while self.feed.canReadLine():
            data = json.loads(bytes(self.feed.readLine()))["live"]
            if isinstance(data, dict):
                self.changed(data)

    def changed(self, data):
        self.live = data
        enabled = data.get("debug", False)
        self.toggle.setText("Stop capture" if enabled else "Start capture")
        self.toggle.setAccessibleName(self.toggle.text())
        self.mode.setText("Recording" if enabled else "Capture off")
        stamp = (data.get("latest_handoff"), data.get("verified_handoff"), data.get("debug_overflow"))
        if not data.get("handoffs"):
            self.forget()
        elif stamp != self.last:
            self.fetch(None if self.following or not self.record else self.record.get("id"))
        self.last = stamp
        if data.get("debug_overflow"):
            self.mode.setText("Handoff too large · not captured")

    def toggle_capture(self):
        self.act("debug_stop" if self.live.get("debug") else "debug_start")

    def act(self, action):
        self.run(lambda: native.live(action), self.changed, button=self.toggle, change="Handoff capture")

    def pick(self, index):
        self.following = False
        self.fetch(self.select.itemData(index))

    def latest(self):
        self.following = True
        self.fetch(None)

    def fetch(self, ident):
        self.ticket += 1
        expected = self.ticket

        def display(receipt):
            if self.ticket == expected:
                self.display(receipt)

        self.run(lambda: native.live("debug_read", id=ident), display)

    def display(self, receipt):
        if "payload" not in receipt:
            self.forget()
            if receipt.get("ids"):
                self.latest()
            return
        self.record = receipt
        with QSignalBlocker(self.select):
            self.select.clear()
            for ident in reversed(receipt["ids"]):
                self.select.addItem(f"Handoff {ident}", ident)
            self.select.setCurrentIndex(self.select.findData(receipt["id"]))
        if self.raw.toPlainText() != receipt["payload"]:
            self.raw.setPlainText(receipt["payload"])
        matched = receipt.get("matches_provider_input")
        self.proof.setText(
            f"{receipt['bytes']:,} bytes   ·   NeoPi live-delegation   ·   "
            + ("Provider input matches byte for byte" if matched else "Provider input not yet verified")
        )
        self.location.setText("SHA-256   " + receipt["sha256"])
        for button in (self.copy_raw, self.export, self.newest, self.erase):
            button.setEnabled(True)

    def copy_payload(self):
        if self.record:
            QApplication.clipboard().setText(self.record["payload"])
            self.shell.notify("Copied the original handoff")

    def save(self):
        record = self.record
        if record:
            self.run(
                lambda: native.save_payload(record, self.session.state.parent / "live-debug"),
                lambda info: self.location.setText("Saved to " + info["path"]),
                button=self.export,
            )

    def dispose(self):
        super().dispose()
        self.feed.abort()
        self.forget()
