"""A text comes back exactly, and columns agree between Neovim and Qt."""
import unittest

from .testing import QtCase
from .columns import measure, to_byte, to_column
from .exact_text import LONGEST_LINE, PICTURES, ExactText, clean, find_flaw


class ExactTextTests(unittest.TestCase):
    def test_every_text_comes_back_as_it_was(self):
        for text in ('', '\n', 'a', 'a\n', 'a\n\n', 'a\r\nb\r\n', 'a\r\nb', 'a\r\nb\n', 'a\rb\n', '\r\n',
                     'x\u2028y\u2029\n', '\ufdd0\ufdd1\ufffc', '\t\x0b\x0c\x1f\x7f\u200b\n', '\ufeffa\n', '🪐é漢\n'):
            with self.subTest(text=text):
                exact = ExactText(text)
                shown = [exact.show(line) for line in exact.lines]
                self.assertEqual(exact.join([exact.restore(line) for line in shown]), text)
                self.assertFalse(set(PICTURES) & set(''.join(shown)))
                self.assertEqual([len(line) for line in shown], [len(line) for line in exact.lines])

    def test_a_picture_that_is_already_in_the_text_is_not_mistaken(self):
        exact = ExactText('␍ and \r here')
        shown = exact.show(exact.lines[0])
        self.assertEqual(shown.count('␍'), 1)
        self.assertEqual(exact.restore(shown), exact.lines[0])

    def test_what_is_no_text_is_refused(self):
        for text in ('a\0b', 'a\ud800b', 'x' * (LONGEST_LINE + 1)):
            with self.assertRaises(ValueError):
                ExactText(text)

    def test_a_final_newline_is_added_only_where_nobody_decided(self):
        self.assertEqual(ExactText('').join(['a']), 'a\n')
        self.assertEqual(ExactText('a').join(['b']), 'b')
        self.assertEqual(ExactText('a\n').join(['']), '')

    def test_flaws_that_neovim_could_send(self):
        self.assertEqual(find_flaw(['fine', '']), '')
        for line in ('x' * (LONGEST_LINE + 1), 'a\nb', 'a\udcffb'):
            self.assertTrue(find_flaw([line]))
        self.assertEqual(clean('a\0b\ud800'), 'ab')


class ColumnTests(QtCase):
    def test_columns_agree(self):
        line = 'aé漢🪐e\u0301z'
        places = [(len(line[:index].encode()), measure(line[:index])) for index in range(len(line) + 1)]
        for byte, column in places:
            self.assertEqual(to_column(line, byte), column)
            self.assertEqual(to_byte(line, column), byte)
        self.assertEqual(to_column(line, 2), 1)  # In the middle of é.
        self.assertEqual(to_column('plain', 3), 3)


if __name__ == '__main__':
    unittest.main()
