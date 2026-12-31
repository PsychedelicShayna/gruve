"""Offers names while someone types.

The list never takes the keyboard. Tab takes the marked name. Enter only does so after the person
has moved in the list, because otherwise it means a new line.
"""
import re
from typing import NamedTuple

from PySide6.QtCore import QObject, QSize, Qt
from PySide6.QtGui import QColor
from PySide6.QtWidgets import QAbstractItemView, QFrame, QListWidget, QListWidgetItem, QStyledItemDelegate
from shiboken6 import isValid

from .colors import style_scrollbars

KINDS = {
    2: 'method', 3: 'function', 4: 'class', 5: 'field', 6: 'variable', 7: 'class', 8: 'interface', 9: 'module',
    10: 'property', 13: 'enum', 14: 'keyword', 20: 'member', 21: 'constant', 22: 'struct', 25: 'type',
}
MOST, VISIBLE = 60, 8
FROM_LETTERS = 2  # After so many letters of a word the names are offered unasked. After a dot, at once.


class Offer(NamedTuple):
    name: str
    kind: str = ''


def find_offers(answer):
    """The plain names in an answer of the language server, best first.

    An offer that also changes the text elsewhere, or runs a command, is left out.
    """
    items = answer.get('items', []) if isinstance(answer, dict) else answer or []
    items = [item for item in items if item.get('label', '').isidentifier()
             and not item.get('additionalTextEdits') and not item.get('command')]
    items.sort(key=lambda item: item.get('sortText', item['label']))
    return list(dict.fromkeys(Offer(item['label'], KINDS.get(item.get('kind'), '')) for item in items))


def match(offers, word):
    """Those that begin with what is typed, with its own capitals first."""
    begin = [offer for offer in offers if offer.name.casefold().startswith(word.casefold())]
    begin.sort(key=lambda offer: not offer.name.startswith(word))
    return [] if [offer.name for offer in begin] == [word] else begin[:MOST]


class Kind(QStyledItemDelegate):
    """Writes what kind of name it is at the right."""

    def __init__(self, parent, color):
        super().__init__(parent)
        self.color = QColor(color)

    def paint(self, painter, option, index):
        super().paint(painter, option, index)
        painter.setPen(self.color)
        painter.drawText(option.rect.adjusted(0, 0, -8, 0), Qt.AlignRight | Qt.AlignVCenter, index.data(Qt.UserRole))


class Suggestions(QListWidget):
    """The list itself. It shows ours, and those that Neovim makes for its own Ctrl+N."""

    def __init__(self, surface, parent):
        super().__init__(parent)
        palette = surface.colors_of_editor
        self.surface = surface
        self.offers = []
        self.setFocusPolicy(Qt.NoFocus)
        self.setFrameShape(QFrame.NoFrame)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setSelectionMode(QAbstractItemView.SingleSelection)
        self.setUniformItemSizes(True)
        self.setItemDelegate(Kind(self, palette.muted))
        self.setAccessibleName('Completions')
        self.setStyleSheet(
            f'QListWidget {{ background: {palette.panel}; color: {palette.text}; border: 1px solid {palette.border}; }}'
            f'QListWidget::item {{ padding: 2px 6px; }}'
            f'QListWidget::item:selected {{ background: {palette.selection}; color: {palette.selected_text}; }}'
            + style_scrollbars(palette))
        self.hide()

    def show_offers(self, offers, chosen, back, area=None):
        """Show the list at the caret, or at an area of the parent. It begins `back` columns before it."""
        if offers != self.offers:
            self.offers = offers
            self.clear()
            for offer in offers:
                item = QListWidgetItem(offer.name)
                item.setData(Qt.UserRole, offer.kind)
                self.addItem(item)
        self.setFont(self.surface.font())
        metrics, parent = self.fontMetrics(), self.parentWidget()
        letters = max(len(offer.name) + len(offer.kind) + 4 for offer in offers)
        height = self.sizeHintForRow(0)
        size = QSize(min(metrics.horizontalAdvance('m') * letters + 24, parent.width()),
                     height * min(len(offers), VISIBLE) + 2)
        if not area:
            area = self.surface.find_caret_area().toAlignedRect()
            area.moveTopLeft(self.surface.viewport().mapTo(parent, area.topLeft()))
        left = area.left() - metrics.horizontalAdvance('m') * back - 7
        below = area.bottom() + 2
        top = below if below + size.height() <= parent.height() else max(area.top() - size.height() - 2, 0)
        self.setGeometry(max(min(left, parent.width() - size.width()), 0), top, size.width(), size.height())
        self.choose(chosen)
        self.show()
        self.raise_()

    def choose(self, row):
        self.setCurrentRow(row)
        if row < 0:
            self.clearSelection()

    def sizeHintForRow(self, row):
        return super().sizeHintForRow(row) or self.fontMetrics().height() + 4


class Completer(QObject):
    """Asks for names, narrows them down while the word grows, and types the chosen one."""

    def __init__(self, surface, suggestions, ask, insert):
        super().__init__(surface)
        self.surface, self.suggestions = surface, suggestions
        self.ask, self.insert = ask, insert  # ask(row, column, done) and insert(word, name).
        self.offers, self.start = [], None   # Where the word begins that the offers are for.
        self.moved = False
        self.asked = 0
        self.vim = False
        suggestions.itemClicked.connect(lambda item: self._take())

    @property
    def is_open(self):
        return bool(self.offers)

    def _find_word(self):
        row, column = self.surface.find_caret_place()
        line = self.surface.document().findBlockByNumber(row).text()
        before = line.encode('utf-16-le')[:2 * column].decode('utf-16-le', 'ignore')
        word = re.search(r'\w*$', before)[0]
        return (row, column - len(word.encode('utf-16-le')) // 2), word, before[:len(before) - len(word)][-1:]

    def measure_word(self):
        """How many columns of a word are before the caret."""
        (_, start), _, _ = self._find_word()
        return self.surface.find_caret_place()[1] - start

    def close(self):
        self.asked += 1  # An answer that is still to come is not wanted any more.
        if self.offers:
            self.offers = []
            self.suggestions.hide()

    def _show(self, word):
        offers = match(self.offers, word)
        if not offers:
            self.close()
            return
        self.moved = False
        self.suggestions.show_offers(offers, 0, len(word))

    def request(self):
        """Ask for the names that fit here."""
        self.asked += 1
        number, (start, _, _) = self.asked, self._find_word()

        def show(answer):
            if number != self.asked or not isValid(self):  # Not wanted any more, or the editor is gone.
                return
            now, word, _ = self._find_word()
            if now == start and self.surface.hasFocus():
                self.offers, self.start = find_offers(answer), start
                self._show(word)

        self.ask(*self.surface.find_caret_place(), show)

    def follow(self, typed):
        """The text or the caret changed. `typed` tells that it was by one more letter."""
        start, word, before = self._find_word()
        if self.is_open and start == self.start and (word or before == '.'):
            self._show(word)
            if typed:  # There can be more than the server sent for a shorter word.
                self.request()
        elif typed and (len(word) >= FROM_LETTERS and not word[0].isdigit() or before == '.' and not word):
            self.close()
            self.request()
        else:
            self.close()

    def _take(self):
        item, (_, word, _) = self.suggestions.currentItem(), self._find_word()
        self.close()
        if item:
            self.insert(word, item.text())

    def _find_action(self, event):
        """What a key does while the list is open: take, or a number of rows to move."""
        key, control = event.key(), event.modifiers() == Qt.ControlModifier
        if control:
            return {Qt.Key_N: 1, Qt.Key_P: -1, Qt.Key_Y: 'take'}.get(key)
        if event.modifiers() & ~Qt.KeypadModifier:
            return None
        if key in (Qt.Key_Return, Qt.Key_Enter):
            return 'take' if self.moved else None
        if key == Qt.Key_Escape and not self.vim:  # With Vim keys it also leaves Insert mode, as always.
            return 'close'
        return {Qt.Key_Down: 1, Qt.Key_Up: -1, Qt.Key_Tab: 'take'}.get(key)

    def wants(self, event):
        return self.is_open and self._find_action(event) is not None

    def press(self, event):
        action = self._find_action(event)
        if action == 'take':
            self._take()
        elif action == 'close':
            self.close()
        else:
            self.suggestions.choose((self.suggestions.currentRow() + action) % self.suggestions.count())
            self.moved = True
