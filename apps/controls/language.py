"""The local Pyright language server sees one untitled, in-memory Python file."""
import json
from pathlib import Path
import re

from PySide6.QtCore import QObject, QProcess, QProcessEnvironment, QTimer, Signal
from PySide6.QtGui import QColor, QTextCharFormat, QTextCursor
from PySide6.QtWidgets import QMenu, QTextEdit

from .gallery import plain
from .syntax import LIMIT
from .theme import GOLD, RED

URI = "file:///draft/filter.py"
BWRAP = "/usr/bin/bwrap"
SERVER = "/usr/bin/pyright-langserver"
MAX_RESPONSE = 8 * 1024 * 1024


def frame(message):
    data = json.dumps({"jsonrpc": "2.0", **message}, ensure_ascii=False).encode()
    return f"Content-Length: {len(data)}\r\n\r\n".encode() + data


class Messages:
    def __init__(self):
        self.buffer = bytearray()

    def feed(self, data):
        self.buffer.extend(data)
        while self.buffer:
            end = self.buffer.find(b"\r\n\r\n")
            if end == -1:
                if len(self.buffer) > 4096:
                    raise ValueError("Invalid language server header")
                return
            header = self.buffer[:end]
            size = re.search(rb"(?im)^Content-Length:\s*(\d+)\s*$", header)
            if not size or int(size[1]) > MAX_RESPONSE:
                raise ValueError("Invalid language server response size")
            stop = end + 4 + int(size[1])
            if len(self.buffer) < stop:
                return
            message = json.loads(self.buffer[end+4:stop])
            del self.buffer[:stop]
            yield message


def selection(document, span):
    cursor = QTextCursor(document)
    for key, mode in (("start", QTextCursor.MoveAnchor), ("end", QTextCursor.KeepAnchor)):
        block = document.findBlockByNumber(span[key]["line"])
        if not block.isValid():
            return None
        cursor.setPosition(block.position()+max(0, min(span[key]["character"], block.length()-1)), mode)
    if not cursor.hasSelection():
        cursor.movePosition(QTextCursor.NextCharacter, QTextCursor.KeepAnchor)
    return cursor


def suggestions(reply, prefix):
    entries = reply.get("items", []) if isinstance(reply, dict) else reply or []
    # Insert a chosen identifier only. Ignore unrelated workspace edits and server commands.
    words = {item["label"] for item in entries if item.get("label", "").isidentifier()
             and not item.get("additionalTextEdits") and not item.get("command")}
    return sorted(words, key=lambda w: (not w.casefold().startswith(prefix.casefold()),
                                        w.startswith("_"), w.casefold()))[:16]


class Language(QObject):
    status = Signal(str)
    notice = Signal(str)
    problem = Signal(str)

    def __init__(self, editor):
        super().__init__(editor)
        self.editor = editor
        self.channel = Messages()
        self.process = QProcess(self)
        self.process.setStandardErrorFile(QProcess.nullDevice())
        self.process.started.connect(self.initialize)
        self.process.readyReadStandardOutput.connect(self.read)
        self.process.errorOccurred.connect(self.unavailable)
        self.process.finished.connect(self.unavailable)
        self.deadline = QTimer(self, singleShot=True, interval=9000)
        self.deadline.timeout.connect(self.unavailable)
        self.timer = QTimer(self, singleShot=True, interval=280)
        self.timer.timeout.connect(self.send_text)
        self.version, self.serial = 0, 1
        self.pending, self.source, self.popup = None, None, None
        self.last_diagnostics = None
        self.problems, self.index = [], -1
        self.ready = self.started = self.stopped = False
        editor.document().contentsChange.connect(self.changed)
        editor.complete.connect(self.complete)

    def start(self):
        if self.started or self.stopped:
            return
        if not Path(BWRAP).is_file() or not Path(SERVER).is_file():
            self.unavailable()
            return
        self.started = True
        self.status.emit("Pyright starting…")
        env = QProcessEnvironment()
        for k, v in (("PATH", "/usr/bin"), ("HOME", "/tmp"), ("LC_ALL", "C.UTF-8")):
            env.insert(k, v)
        self.process.setProcessEnvironment(env)
        self.deadline.start()
        self.process.start(BWRAP, [
            "--unshare-all", "--die-with-parent", "--ro-bind", "/usr", "/usr",
            "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib", "/lib64", "--proc", "/proc",
            "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/draft", "--chdir", "/draft", SERVER, "--stdio"])

    def initialize(self):
        self.send("initialize", {"processId": None, "rootUri": "file:///draft",
                                 "workspaceFolders": [{"name": "draft", "uri": "file:///draft"}],
                                 "capabilities": {"textDocument": {"publishDiagnostics": {"versionSupport": True}}}}, 1)

    def send(self, method, params, ident=None):
        message = {"method": method, "params": params}
        if ident is not None:
            message["id"] = ident
        self.process.write(frame(message))

    def read(self):
        if self.stopped:
            return
        try:
            for message in self.channel.feed(bytes(self.process.readAllStandardOutput())):
                self.receive(message)
        except (ValueError, LookupError, TypeError, AttributeError):
            self.unavailable()

    def receive(self, message):
        method, ident = message.get("method"), message.get("id")
        if method and ident is not None:
            self.process.write(frame({"id": ident, "result": None}))
        elif ident == 1:
            if "error" in message:
                self.unavailable()
                return
            self.deadline.stop()
            self.ready = True
            self.send("initialized", {})
            self.send_text()
        elif method == "textDocument/publishDiagnostics":
            params = message["params"]
            if params.get("uri") == URI and params.get("version") == self.version:
                self.last_diagnostics = params["diagnostics"][:80]
                if self.source == plain(self.editor):
                    self.display(self.last_diagnostics)
        elif self.pending and ident == self.pending[0]:
            _, version, pos = self.pending
            self.pending = None
            if self.valid(version, pos):
                self.offer(message.get("result"), version, pos)

    def changed(self, _, removed, added):
        if self.stopped or not (removed or added):
            return
        self.pending = None
        self.clear()
        if self.ready:
            self.status.emit("Checking…")
            self.timer.start()

    def send_text(self):
        if not self.ready:
            return
        self.timer.stop()
        source = plain(self.editor)
        if len(source) > LIMIT:
            self.status.emit("Large file · LSP paused")
            return
        if self.source == source:
            # Pyright can ignore identical contents, even with a fresh version.
            if self.last_diagnostics is not None:
                self.display(self.last_diagnostics)
            return
        self.last_diagnostics = None
        self.version += 1
        self.source = source
        doc = {"uri": URI, "version": self.version}
        self.status.emit("Checking…")
        if self.version == 1:
            self.send("textDocument/didOpen", {"textDocument": {**doc, "languageId": "python", "text": source}})
        else:
            self.send("textDocument/didChange", {"textDocument": doc, "contentChanges": [{"text": source}]})

    def clear(self):
        self.problems, self.index = [], -1
        self.editor.diagnostics = []
        self.editor.cursor_update()
        self.problem.emit("")

    def display(self, diagnostics):
        self.clear()
        for item in diagnostics:
            cursor = selection(self.editor.document(), item["range"])
            if cursor is None:
                continue
            color = RED if item.get("severity") == 1 else GOLD
            mark = QTextEdit.ExtraSelection()
            mark.format.setUnderlineStyle(QTextCharFormat.WaveUnderline)
            mark.format.setUnderlineColor(QColor(color))
            mark.cursor = cursor
            self.editor.diagnostics.append(mark)
            self.problems.append((cursor, f"Line {item['range']['start']['line']+1}  ·  {item['message']}"))
        self.editor.cursor_update()
        count = len(self.problems)
        self.status.emit("Pyright" + (f" · {count} issue" + ("s" if count != 1 else "") if count else " · Clear"))
        if count:
            self.problem.emit(self.problems[0][1])

    def jump(self):
        if self.problems:
            self.index = (self.index+1) % len(self.problems)
            cursor, message = self.problems[self.index]
            self.editor.setTextCursor(cursor)
            self.editor.setFocus()
            self.problem.emit(message)

    def complete(self):
        if not self.ready or self.editor.textCursor().hasSelection():
            self.notice.emit("Completion needs Pyright and a single cursor.")
            return
        if self.timer.isActive() or self.source != plain(self.editor):
            self.send_text()
        if self.source != plain(self.editor):
            return
        self.serial += 1
        cursor = self.editor.textCursor()
        self.pending = self.serial, self.version, cursor.position()
        self.send("textDocument/completion", {"textDocument": {"uri": URI},
                  "position": {"line": cursor.blockNumber(), "character": cursor.positionInBlock()}}, self.serial)

    def valid(self, version, position):
        cursor = self.editor.textCursor()
        return (self.ready and self.version == version and self.source == plain(self.editor)
                and not cursor.hasSelection() and position == cursor.position() and self.editor.isEnabled())

    def offer(self, reply, version, pos):
        cursor = self.editor.textCursor()
        cursor.movePosition(QTextCursor.StartOfBlock, QTextCursor.KeepAnchor)
        word = re.search(r"\w*$", cursor.selectedText())[0]
        choices = suggestions(reply, word)
        if not choices:
            self.notice.emit("Pyright found no local completions here.")
            return
        if not self.editor.hasFocus():
            return
        popup = QMenu(self.editor)
        self.popup = popup
        popup.aboutToHide.connect(popup.deleteLater)
        for name in choices:
            action = popup.addAction(name)
            action.triggered.connect(lambda _, value=name: self.insert(version, pos, word, value))
        point = self.editor.viewport().mapToGlobal(self.editor.cursorRect().bottomLeft())
        popup.popup(point, popup.actions()[0])
        popup.setActiveAction(popup.actions()[0])

    def insert(self, version, pos, word, value):
        if self.valid(version, pos):
            cursor = self.editor.textCursor()
            cursor.setPosition(pos - len(word.encode("utf-16-le"))//2, QTextCursor.KeepAnchor)
            cursor.insertText(value)
            self.editor.setTextCursor(cursor)

    def unavailable(self, *_):
        if not self.stopped:
            self.stop()
            self.clear()
            self.status.emit("Pyright unavailable")

    def stop(self):
        self.stopped = True
        self.timer.stop()
        self.deadline.stop()
        self.ready = False
        if self.process.state() != QProcess.NotRunning:
            self.process.closeWriteChannel()
            if not self.process.waitForFinished(140):
                self.process.kill()
                self.process.waitForFinished(200)
