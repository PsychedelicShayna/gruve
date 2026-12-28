"""The colors of the editor, and putting them on the text without changing it."""
from dataclasses import dataclass, field

from PySide6.QtGui import QColor, QFont, QTextCharFormat, QTextLayout

from .columns import measure, to_column
from .mirror import find_difference

KEPT = 2  # Rows of a change that keep their colors until the new ones arrive.

# Names are those of Tree-sitter highlight queries. "markup.heading.2" falls back to "markup.heading".
SYNTAX = {
    'comment': '#9aa9bc italic', 'string': '#82e6c1', 'string.escape': '#ffda80', 'none': '#edeff6',
    'number': '#ffda80', 'constant': '#ffda80', 'boolean': '#ffda80', 'keyword': '#daa8ff',
    'function': '#84cfff', 'function.call': '#b8caff', 'type': '#84dedf', 'attribute': '#f8ab99',
    'variable.builtin': '#f8ab99', 'label': '#84dedf',
    'markup.heading': '#84cfff bold', 'markup.strong': '#edeff6 bold', 'markup.italic': '#edeff6 italic',
    'markup.raw': '#82e6c1', 'markup.link': '#b8caff', 'markup.list': '#daa8ff', 'markup.quote': '#abb9ca italic',
}


@dataclass(frozen=True)
class Palette:
    """The defaults suit a dark window. Text on every background has a contrast of at least 4.5 to 1."""
    background: str = '#121923'
    text: str = '#edeff6'
    muted: str = '#abb9ca'
    number: str = '#8090a8'
    accent: str = '#82e6c1'
    on_accent: str = '#112a25'
    current_line: str = '#202b39'
    selection: str = '#315a57'
    selected_text: str = '#fbffff'
    match: str = '#40391f'
    found: str = '#ffda80'
    on_found: str = '#241d05'
    error: str = '#ff9e97'
    warning: str = '#ffda80'
    panel: str = '#1d2532'
    border: str = '#354254'
    syntax: dict = field(default_factory=lambda: dict(SYNTAX))


def style_scrollbars(palette):
    return (f'QScrollBar {{ background: transparent; border: 0; }}'
            f'QScrollBar:vertical {{ width: 10px; }} QScrollBar:horizontal {{ height: 10px; }}'
            f'QScrollBar::handle {{ background: {palette.border}; border-radius: 4px; margin: 1px; }}'
            f'QScrollBar::handle:hover {{ background: {palette.number}; }}'
            f'QScrollBar::handle:disabled {{ background: transparent; }}'
            f'QScrollBar::handle:vertical {{ min-height: 30px; }} QScrollBar::handle:horizontal {{ min-width: 30px; }}'
            f'QScrollBar::add-line, QScrollBar::sub-line {{ width: 0; height: 0; }}'
            f'QScrollBar::add-page, QScrollBar::sub-page {{ background: none; }}')


def find_style(name, styles):
    """The style of a capture, or of what it is a kind of."""
    while name and name not in styles:
        name = name.rpartition('.')[0]
    return name


def move_spans(spans, old, new):
    """The spans of a line after a change of it. What is typed at the end of one belongs to it."""
    start, old_stop, new_stop = find_difference(old, new)
    start, stop, by = measure(old[:start]), measure(old[:old_stop]), measure(new[:new_stop]) - measure(old[:old_stop])

    def move(column):
        return column + by if column >= stop else min(column, stop + by) if column > start else column

    ends = [(move(begin), move(begin + length), name) for begin, length, name in spans]
    return tuple((begin, end - begin, name) for begin, end, name in ends if end > begin)


class SyntaxColors:
    """What color each row has. It follows the text, so a row that only moved needs no new colors."""

    def __init__(self, text, palette):
        self.text = text
        self.formats = {}
        for name, style in palette.syntax.items():
            color, *words = style.split()
            self.formats[name] = made = QTextCharFormat()
            made.setForeground(QColor(color))
            made.setFontItalic('italic' in words)
            if 'bold' in words:
                made.setFontWeight(QFont.Bold)
        self.styles = {}  # The style found for each capture so far.
        self.rows = [()] * len(text.lines)
        text.changed.connect(self._follow)

    def _put(self, block, spans):
        ranges = []
        for start, length, name in spans:
            span = QTextLayout.FormatRange()
            span.start, span.length, span.format = start, length, self.formats[name]
            ranges.append(span)
        block.layout().setFormats(ranges)
        self.text.document.markContentsDirty(block.position(), block.length())

    def _has(self, block, spans):
        parts = block.layout().formats()
        return len(parts) == len(spans) and all(
            part.start == start and part.length == length and part.format == self.formats[name]
            for part, (start, length, name) in zip(parts, spans))

    def restore(self, row):
        """Color a row again, if Qt gave its colors to another one or used its own."""
        if 0 <= row < len(self.rows):
            block = self.text.document.findBlockByNumber(row)
            if not self._has(block, self.rows[row]):  # Only then, because the row is laid out again for it.
                self._put(block, self.rows[row])

    def _follow(self, first, old, new_end):
        """Rows keep their old colors until the new ones arrive, but Qt drops those of many rows at once."""
        old_end = first + len(old)
        kept = self.rows[first:old_end][:KEPT]
        if len(old) == 1 == new_end - first:
            kept = [move_spans(kept[0], old[0], self.text.lines[first])]
        self.rows[first:old_end] = [*kept, *[()] * (new_end - first)][:new_end - first]
        for row in {first - 1, *range(first, min(new_end, first + KEPT)), new_end}:
            self.restore(row)

    def _divide(self, first, last, spans):
        """The spans of each row, in Qt's columns."""
        lines, rows = self.text.lines, [[] for _ in range(first, last)]
        for start_row, start, end_row, end, capture in spans:
            if capture not in self.styles:
                self.styles[capture] = find_style(capture, self.formats)
            if not self.styles[capture]:
                continue
            for row in range(max(start_row, first), min(end_row + 1, last)):
                line = lines[row]
                left = to_column(line, start) if row == start_row else 0
                right = to_column(line, end) if row == end_row else measure(line)
                if right > left:
                    rows[row - first].append((left, right - left, self.styles[capture]))
        return rows

    def paint(self, first, last, spans):
        """Color rows first to last. Spans are (row, byte, end row, end byte, capture), outer ones first."""
        last = min(last, len(self.rows))
        block = self.text.document.findBlockByNumber(first)
        for row, found in enumerate(self._divide(first, last, spans), first):
            found = tuple(found)
            if found != self.rows[row]:
                self.rows[row] = found
                self._put(block, found)
            block = block.next()

    def clear(self):
        self.paint(0, len(self.rows), [])
