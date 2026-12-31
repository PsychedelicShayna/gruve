"""What part of the text is on screen, and the Vim keys that depend on it.

A row here is a row as the eye counts them: a wrapped line is several. Rows can differ in height,
because another font steps in for some characters. Where lines are not wrapped, every key does
exactly what it does in Neovim (test_viewport.py compares the two).
"""
from contextlib import contextmanager
from typing import NamedTuple

from PySide6.QtGui import QTextBlock, QTextLine
from PySide6.QtWidgets import QPlainTextEdit

from .columns import to_byte, to_column

SLACK = .01  # Pixels by which a row may stick out, because sums of heights are not exact.


class Row(NamedTuple):
    block: QTextBlock
    index: int  # Which of its rows, for a wrapped line.

    @property
    def number(self):
        return self.block.blockNumber()

    @property
    def line(self):
        layout = self.block.layout()
        if self.index >= layout.lineCount():  # Qt itself would crash.
            raise IndexError('this row is not laid out')
        return layout.lineAt(self.index)

    @property
    def height(self):
        """The room that it takes. That can be a little more than its letters do, because Qt rounds up."""
        layout, following = self.block.layout(), self.index + 1
        end = layout.lineAt(following).y() if following < layout.lineCount() else layout.boundingRect().bottom()
        return end - self.line.y()


class Viewport:
    def __init__(self, surface, text):
        self.surface, self.text = surface, text
        self.moving = False    # The editor scrolls, not the person.
        self.half = 0          # The last count given to Ctrl+D or Ctrl+U, which Vim keeps using.
        self.wish = None       # (row, byte, x): after gj the next gj keeps to the same x.

    # Rows --------------------------------------------------------------------------------

    @property
    def wraps(self):
        return self.surface.lineWrapMode() != QPlainTextEdit.NoWrap

    def _count_rows(self, block):
        self.surface.blockBoundingRect(block)  # Lays it out, if it was not yet.
        return block.layout().lineCount()

    def find_row(self, number, column=0):
        """The row that shows a column of a line."""
        block = self.surface.document().findBlockByNumber(number)
        rows = self._count_rows(block)
        line = block.layout().lineForTextPosition(column)
        return Row(block, line.lineNumber() if line.isValid() else rows - 1)

    def find_top(self):
        block = self.surface.firstVisibleBlock()
        above = self.surface.verticalScrollBar().value() - block.firstLineNumber()
        return Row(block, min(max(above, 0), self._count_rows(block) - 1))

    def _find_last(self):
        block = self.surface.document().lastBlock()
        return Row(block, self._count_rows(block) - 1)

    def walk(self, row, count):
        """The row so many further down, or up when negative, and how many there really were."""
        block, index, left = row.block, row.index, abs(count)
        rows = self._count_rows(block)
        while left:
            step = min(rows - 1 - index if count > 0 else index, left)
            index += step if count > 0 else -step
            left -= step
            if left:
                other = block.next() if count > 0 else block.previous()
                if not other.isValid():
                    break
                block, rows, left = other, self._count_rows(other), left - 1
                index = 0 if count > 0 else rows - 1
        return Row(block, index), abs(count) - left

    def climb(self, row, room):
        """The highest row above this one that is not further away than so many pixels."""
        while True:
            above, moved = self.walk(row, -1)
            room -= above.height
            if not moved or room < -SLACK:
                return row
            row = above

    def _find_edge(self, row):
        return self.surface.blockBoundingGeometry(row.block).top() + row.line.y()

    def find_y(self, row):
        """How far the row is below the one at the top, and its height."""
        return self._find_edge(row) - self._find_edge(self.find_top()), row.height

    def is_in_sight(self, row, height):
        """Whether all of the row is on screen, if that is so many pixels high."""
        y, own_height = self.find_y(row)
        return -SLACK <= y and y + own_height <= height + SLACK

    def count_page(self):
        """How many whole rows fit."""
        row, count, room = self.find_top(), 0, self.surface.viewport().height()
        while room + SLACK >= (height := row.height):
            room, count = room - height, count + 1
            row, moved = self.walk(row, 1)
            if not moved:  # The text ends here, but not the page.
                return count + int(room // height)
        return max(count, 1)

    def find_shown(self):
        """The first line on screen and the one after the last."""
        bottom = self.surface.viewport().height()
        first = block = self.surface.firstVisibleBlock()
        y = self.surface.blockBoundingGeometry(first).translated(self.surface.contentOffset()).top()
        while block.isValid() and y < bottom:
            y += self.surface.blockBoundingRect(block).height()
            block = block.next()
        return first.blockNumber(), block.blockNumber() if block.isValid() else self.surface.blockCount()

    # Scrolling ---------------------------------------------------------------------------

    @contextmanager
    def held(self):
        """The same text stays at the top, whatever happens in here. Scrolling in here is ours."""
        # Not the value of the scroll bar: Qt counts a wrapped line as one row until it is drawn.
        top, sideways = self.find_top(), self.surface.horizontalScrollBar().value()
        number, column, was_moving = top.number, top.line.textStart(), self.moving
        self.moving = True
        try:
            yield
            self.put_on_top(self.find_row(min(number, self.surface.blockCount() - 1), column))
            self.surface.horizontalScrollBar().setValue(sideways)
        finally:
            self.moving = was_moving

    @contextmanager
    def laid_out_again(self, height):
        """For what changes the size of the view or of the letters. If the caret was on screen, it still is.

        `height` is that of the view before the change.
        """
        place = self.surface.find_caret_place()
        was_in_sight = self.is_in_sight(self.find_row(*place), height)
        with self.held():
            yield
        if was_in_sight:
            self.reveal(*place)

    def _set(self, bar, value):
        was_moving, self.moving = self.moving, True
        bar.setValue(round(value))
        self.moving = was_moving

    def fit_range(self):
        """Have Qt set the length of its scroll bar again.

        Setting it can move the view, for which more text is laid out, and Qt does not count that.
        """
        layout, was_moving = self.surface.document().documentLayout(), self.moving
        self.moving = True
        layout.documentSizeChanged.emit(layout.documentSize())
        self.moving = was_moving

    def put_on_top(self, row):
        bar, value = self.surface.verticalScrollBar(), row.block.firstLineNumber() + row.index
        if value > bar.maximum():
            self.fit_range()
        self._set(bar, value)

    def scroll(self, count):
        """Move the view by so many rows. How many it really moved."""
        row, moved = self.walk(self.find_top(), count)
        if moved:
            self.put_on_top(row)
        return moved

    def _put_below(self, row, above):
        """Scroll until so many rows are above this one, but leave no empty space under the last line."""
        last = self._find_last()
        limit = self.climb(last, self.surface.viewport().height() - last.height)
        self.put_on_top(min(self.walk(row, -above)[0], limit, key=lambda place: (place.number, place.index)))

    def reveal(self, number, column):
        """Scroll just far enough to show a place, or put it in the middle if it was far away, like Neovim."""
        row, room = self.find_row(number, column), self.surface.viewport().height()
        y, height = self.find_y(row)
        if y < -SLACK:
            page = self.count_page()
            if round(-y / height) >= max(page // 2 - 1, 2):
                self._put_below(row, (page - 1) // 2)
            else:
                self.put_on_top(row)
        elif (missing := y + height - room) > SLACK:
            page, top, steps = self.count_page(), self.find_top(), 0
            while missing > SLACK and steps <= page + 1:
                missing -= top.height
                top, steps = self.walk(top, 1)[0], steps + 1
            if steps > page + 1:
                self._put_below(row, (page - 1) // 2)
            elif steps >= (page + 3) // 2 + page // 2 - self.walk(row, page // 2)[1]:
                self._put_below(row, page // 2)
            else:
                self.put_on_top(top)
        if not self.is_in_sight(row, room):  # Rows of different height, or a very low window.
            self.put_on_top(self.climb(row, room - height))
        self._reveal_column(row.line, column)

    def _reveal_column(self, line, column):
        if self.wraps:
            return
        x, width = line.cursorToX(column)[0], self.surface.fontMetrics().horizontalAdvance('m')
        bar, room = self.surface.horizontalScrollBar(), self.surface.viewport().width()
        if x < bar.value():
            self._set(bar, max(x - 2 * width, 0))
        elif x + 2 * width > bar.value() + room:
            self._set(bar, x + 3 * width - room)

    # Vim keys ----------------------------------------------------------------------------

    def _aim(self, row, x):
        """The place in a row that is nearest to x, as [line, byte]. x is kept for the next key."""
        line, text = row.line, self.text.lines[row.number]
        last = line.textStart() + max(line.textLength() - 1, 0)
        # One pixel further, because the edge of a letter is not exactly the same in every row.
        column = min(line.xToCursor(x + 1, QTextLine.CursorOnCharacter), last)
        place = [row.number, to_byte(text, column)]
        self.wish = (*place, x)
        return place

    def _go(self, row, x):
        """To a row: Vim remembers the column itself, unless lines are wrapped."""
        return self._aim(row, x) if self.wraps else [row.number]

    def _keep(self, cursor, x):
        """The view has moved. The cursor only moves if it is no longer in sight."""
        top = self.find_top()
        bottom = self.walk(top, self.count_page() - 1)[0]
        at, first, last = ((row.number, row.index) for row in (cursor, top, bottom))
        return self._go(top, x) if at < first else self._go(bottom, x) if at > last else None

    def find_kept_place(self, number, column):
        """Where the cursor has to go to stay in sight, like the answer of `look`."""
        cursor = self.find_row(number, column)
        return self._keep(cursor, cursor.line.cursorToX(column)[0])

    def _go_to_text(self, number):
        """To the first character of a line that is not blank."""
        text = self.text.lines[number]
        return [number, len(text[:len(text) - len(text.lstrip())].encode())]

    def look(self, key, count, number, byte):
        """Do a Vim key. Returns the new place of the cursor, or None if it stays.

        That is [line] to keep the column that j and k keep, [line, byte], or [line, byte, True] to go
        to that byte without forgetting the column.
        """
        column = to_column(self.text.lines[number], byte)
        cursor = self.find_row(number, column)
        x = cursor.line.cursorToX(column)[0]
        if self.wish and self.wish[:2] == (number, byte):
            x = self.wish[2]
        self.wish = None

        if key in ('<C-e>', '<C-y>'):
            self.scroll((count or 1) * (1 if key == '<C-e>' else -1))
            return self._keep(cursor, x)
        if key in ('<C-d>', '<C-u>'):
            return self._scroll_half(1 if key == '<C-d>' else -1, count, cursor, x)
        if key in ('<C-f>', '<C-b>'):
            return self._scroll_page(1 if key == '<C-f>' else -1, count or 1, x)
        if key in ('H', 'M', 'L'):
            return [self._find_on_screen(key, count).number]
        if key in ('gj', 'gk'):
            return self._go(self.walk(cursor, (count or 1) * (1 if key == 'gj' else -1))[0], x)
        if key in ('g0', 'g^', 'g$', 'gm'):
            return self._go_along(key, count, cursor)
        if key in ('zh', 'zl', 'zH', 'zL', 'zs', 'ze'):
            return self._shift(key, count or 1, cursor, column)
        return self._place_line(key, count, cursor, byte)

    def _scroll_half(self, direction, count, cursor, x):
        page = self.count_page()
        self.half = min(count or self.half or max(page // 2, 1), page)
        view = self.half
        if direction > 0:  # Nothing below the last line needs to be shown.
            view = min(view, max(self.walk(self.find_top(), page + view - 1)[1] + 1 - page, 0))
        row, moved = self.walk(cursor, direction * self.half)
        if self.scroll(direction * view) or moved:
            return self._go(row, x)

    def _scroll_page(self, direction, count, x):
        """Two rows stay in sight, or fewer when no more are left on that side."""
        page, top = self.count_page(), self.find_top()
        if direction > 0:
            kept = 2 if self.walk(top, page)[1] == page else 0
        else:
            kept = self.walk(top, 2)[1]
        if self.scroll(direction * count * max(page - kept, 1)):
            top = self.find_top()
            return self._go(top if direction > 0 else self.walk(top, self.count_page() - 1)[0], x)

    def _find_on_screen(self, key, count):
        top, page = self.find_top(), self.count_page()
        if top.index:  # The top of the view can be the middle of a wrapped line.
            following = top.block.next()
            top = Row(following, 0) if following.isValid() else top
        shown = self.walk(top, page - 1)[1]
        steps = {'H': (count or 1) - 1, 'M': (min(shown + 1, page) - 1) // 2, 'L': shown - (count or 1) + 1}[key]
        return self.walk(top, min(max(steps, 0), shown))[0]

    def _go_along(self, key, count, cursor):
        line, text = cursor.line, self.text.lines[cursor.number]
        start, end = line.textStart(), line.textStart() + max(line.textLength() - 1, 0)
        if key == 'g$':
            row = self.walk(cursor, count - 1)[0] if count > 1 else cursor
            line = row.line
            return [row.number, to_byte(self.text.lines[row.number], line.textStart() + max(line.textLength() - 1, 0))]
        if key == 'gm':
            middle = self.surface.horizontalScrollBar().value() + self.surface.viewport().width() / 2
            return self._aim(cursor, middle)[:2]
        if not self.wraps:
            start = line.xToCursor(self.surface.horizontalScrollBar().value(), QTextLine.CursorOnCharacter)
        shown = self.surface.document().findBlockByNumber(cursor.number).text()
        while key == 'g^' and start < end and shown[start:start + 1].isspace():
            start += 1
        return [cursor.number, to_byte(text, min(start, end))]

    def _shift(self, key, count, cursor, column):
        """Scroll sideways, where lines are not wrapped."""
        if self.wraps:
            return None
        bar, room = self.surface.horizontalScrollBar(), self.surface.viewport().width()
        width, x = self.surface.fontMetrics().horizontalAdvance('m'), cursor.line.cursorToX(column)[0]
        half = max(int(room / width) // 2, 1)
        target = {
            'zh': bar.value() - count * width, 'zl': bar.value() + count * width,
            'zH': bar.value() - count * half * width, 'zL': bar.value() + count * half * width,
            'zs': x, 'ze': x + width - room,
        }[key]
        self._set(bar, target)
        left, right = bar.value(), bar.value() + room - width
        if left <= x <= right:
            return None
        return self._aim(cursor, left + width - 1 if x < left else right)[:2]

    def _place_line(self, key, count, cursor, byte):
        """zt, zz and zb put the cursor's row at the top, middle or bottom; z<CR>, z. and z- also go to its text."""
        number = min(count, len(self.text.lines)) - 1 if count else cursor.number
        line, to_text = self.text.lines[number], key in ('z<CR>', 'z.', 'z-')
        place = self._go_to_text(number) if to_text else [number, min(byte, len(line.encode())), True]
        row = self.find_row(number, to_column(line, place[1]))
        room = self.surface.viewport().height() - row.height  # For the other rows.
        share = {'zt': 0, 'z<CR>': 0, 'zz': .5, 'z.': .5, 'zb': 1, 'z-': 1}[key]
        self.put_on_top(self.climb(row, room * share))
        return place if count or to_text else None
