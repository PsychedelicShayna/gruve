"""Color a draft without importing it. The system Neovim supplies a Python parser."""
import io
import json
import keyword
from pathlib import Path
import subprocess
import tempfile
import tokenize

from PySide6.QtCore import QTimer, Signal
from PySide6.QtGui import QColor, QSyntaxHighlighter, QTextCharFormat

from .gallery import plain
from .theme import GOLD, MINT, SKY

LIMIT = 128 * 1024
COLORS = {"comment": "#8b9aae", "string": MINT, "number": GOLD, "constant": GOLD,
          "keyword": "#daa8ff", "definition": "#84cfff", "call": SKY,
          "decorator": "#f8ab99", "type": "#84dedf"}


def tokens(source):
    """Fallback for machines with no local Tree-sitter. Return UTF-8 byte ranges too."""
    lines = source.split("\n")
    offsets = [0]
    for line in lines:
        offsets.append(offsets[-1] + len(line.encode()) + 1)

    def byte(point):
        row, column = point
        return offsets[row-1] + len(lines[row-1][:column].encode())

    kinds = {tokenize.NUMBER: "number", tokenize.STRING: "string", tokenize.COMMENT: "comment"}
    try:
        for t in tokenize.generate_tokens(io.StringIO(source).readline):
            kind = kinds.get(t.type)
            if t.type == tokenize.NAME and keyword.iskeyword(t.string):
                kind = "keyword"
            if kind:
                yield byte(t.start), byte(t.end), kind
    except (tokenize.TokenError, SyntaxError):
        pass  # A half-written statement still has a useful prefix.


def by_line(source, spans):
    """Split multi-line captures and convert UTF-8 offsets to Qt's UTF-16 columns."""
    positions, widths = {}, []
    row = col = offset = 0
    for char in source:
        positions[offset] = row, col
        offset += len(char.encode())
        if char == "\n":
            widths.append(col)
            row, col = row+1, 0
        else:
            col += 2 if ord(char) > 0xffff else 1
    positions[offset] = row, col
    widths.append(col)
    lines = {}
    for first, end, kind in spans:
        if first not in positions or end not in positions or kind not in COLORS:
            continue
        start, column = positions[first]
        finish, right = positions[end]
        for no in range(start, finish+1):
            left = column if no == start else 0
            length = (right if no == finish else widths[no]) - left
            if length > 0:
                lines.setdefault(no, []).append((left, length, kind))
    return lines


def parse(source):
    if len(source) > LIMIT:
        return "Large file", {}
    if Path("/usr/bin/nvim").exists():
        script = Path(__file__).resolve().with_name("python_highlight.lua")
        try:
            with tempfile.TemporaryDirectory(prefix="gruve-color-") as folder:
                out = subprocess.run(
                    ["/usr/bin/nvim", "--headless", "-u", "NONE", "-i", "NONE", "-n", "--noplugin",
                     "-l", str(script)], cwd=folder, timeout=2, check=True,
                    env={"HOME": folder, "PATH": "/usr/bin", "LC_ALL": "C.UTF-8", "NVIM_LOG_FILE": "/dev/null"},
                    input=source.encode(), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
                return "Tree-sitter", by_line(source, json.loads(out.stdout))
        except (OSError, subprocess.SubprocessError, ValueError, TypeError):
            pass
    return "Python tokens", by_line(source, tokens(source))


class Syntax(QSyntaxHighlighter):
    parser = Signal(str)

    def __init__(self, editor, page):
        super().__init__(editor.document())
        self.page, self.editor = page, editor
        self.lines = {}
        self.formats = {}
        for key, color in COLORS.items():
            style = QTextCharFormat()
            style.setForeground(QColor(color))
            if key == "comment":
                style.setFontItalic(True)
            self.formats[key] = style
        self.busy = False
        self.previous = None
        self.timer = QTimer(self, singleShot=True, interval=210)
        self.timer.timeout.connect(self.scan)
        self.document().contentsChange.connect(self.changed)

    def changed(self, _, removed, added):
        if removed or added:
            self.timer.start()

    def scan(self):
        if self.busy:
            return
        source = plain(self.editor)
        if source == self.previous:
            return
        self.busy = True

        def apply(result):
            if source == plain(self.editor):
                name, self.lines = result
                self.previous = source
                self.parser.emit(name)
                self.rehighlight()

        def finish():
            self.busy = False
            if source != plain(self.editor):
                self.timer.start()

        self.page.run(lambda: parse(source), apply, finally_=finish)

    def highlightBlock(self, _):
        for start, length, key in self.lines.get(self.currentBlock().blockNumber(), ()):
            self.setFormat(start, length, self.formats[key])
