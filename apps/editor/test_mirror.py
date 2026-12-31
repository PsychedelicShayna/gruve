"""The Qt document and the lines stay equal, and change no more than needed."""
import random
import unittest

from .testing import QtCase
from PySide6.QtGui import QTextCursor, QTextDocument
from PySide6.QtWidgets import QPlainTextDocumentLayout

from .exact_text import PICTURES
from .mirror import MirroredText, find_difference


class MirrorTests(QtCase):
    def setUp(self):
        self.document = QTextDocument()
        self.document.setDocumentLayout(QPlainTextDocumentLayout(self.document))
        self.text = MirroredText(self.document)
        self.random = random.Random(7)

    def check(self):
        shown = self.document.toRawText().replace('\u2029', '\n').split('\n')
        self.assertEqual([self.text.exact.restore(line) for line in shown], self.text.lines)

    def make_word(self):
        return ''.join(self.random.choice('ab é🪐\t' + ''.join(PICTURES)) for _ in range(self.random.randrange(6)))

    def test_changes_from_neovim(self):
        self.text.load('one\ntwo\r\nthree\n')
        self.text.changed_here.connect(self.fail)
        for _ in range(1500):
            size = len(self.text.lines)
            first = self.random.randrange(size + 1)
            old_end = self.random.randrange(first, size + 1)
            new = [self.make_word() for _ in range(self.random.randrange(4))]
            self.text.write(first, old_end, new if new or old_end - first < size else [''])
            self.check()

    def test_changes_from_qt(self):
        told = []
        self.text.load('one\ntwo\nthree\n')
        self.text.changed_here.connect(lambda first, old_end, lines: told.append((first, old_end, lines)))
        for _ in range(1500):
            before, size = list(self.text.lines), self.document.characterCount()
            cursor = QTextCursor(self.document)
            start = self.random.randrange(size)
            cursor.setPosition(start)
            cursor.setPosition(min(start + self.random.randrange(12), size - 1), QTextCursor.KeepAnchor)
            cursor.insertText(self.random.choice(['', 'x', 'yy\nz', '\n', 'é\n\n🪐']))
            self.check()
            for first, old_end, lines in told:  # What it announces leads from the old text to the new one.
                before[first:old_end] = lines
            self.assertEqual(before, self.text.lines)
            told.clear()

    def test_a_screen_reader_hears_only_what_changed(self):
        """Qt announces the place and length of each change of its document, and these are the same."""
        self.text.load('def tidy(text):\n    return text\n\n# the end\n')
        heard = []
        self.document.contentsChange.connect(lambda *change: heard.append(change))
        for first, old_end, new, expected in (
            (1, 2, ['    return text.strip()'], (31, 0, 8)),
            (3, 4, ['# the very end'], (47, 0, 5)),
            (2, 2, ['x'], (39, 0, 2)),
            (0, 1, [], (0, 16, 0)),
        ):
            self.text.write(first, old_end, new)
            self.assertEqual(heard, [expected])
            heard.clear()
        self.text.write(0, 1, self.text.lines[:1])
        self.assertEqual(heard, [])

    def test_the_difference_of_two_texts(self):
        for old, new in (
            ('', ''), ('abc', 'abxc'), ('aaa', 'aaaa'), ('abc', ''), ('', 'x'), ('ab', 'ba'), ('aba', 'aa'),
        ):
            start, old_end, new_end = find_difference(old, new)
            self.assertEqual(old[:start] + new[start:new_end] + old[old_end:], new)

    def test_a_text_that_is_refused_changes_nothing(self):
        self.text.load('kept\n')
        with self.assertRaises(ValueError):
            self.text.load('a\0b')
        self.assertEqual(self.text.read(), 'kept\n')
        self.check()


if __name__ == '__main__':
    unittest.main()
