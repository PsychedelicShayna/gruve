"""Completion: what is offered, when, and which keys still belong to the text."""
import unittest

from .testing import ServedCase, needs_pyright, EditorCase
from PySide6.QtCore import QPoint, Qt
from PySide6.QtTest import QTest

from .completion import MOST, Offer, find_offers, match
from .drive import wait
from .stand_in import NAMES


class OfferTests(unittest.TestCase):
    def test_only_plain_names_are_offered(self):
        """One that also changes the text elsewhere would do so unseen."""
        offers = find_offers({'items': NAMES})
        self.assertEqual(offers, [
            Offer('split', 'method'), Offer('Splice', 'class'),
            Offer('splitlines', 'method'), Offer('strip', 'method'),
        ])
        for nothing in (None, [], {}, {'items': []}):
            self.assertEqual(find_offers(nothing), [])

    def test_those_that_fit_what_is_typed(self):
        offers = find_offers(NAMES)
        for word, expected in (
            ('', ['split', 'Splice', 'splitlines', 'strip']), ('spl', ['split', 'splitlines', 'Splice']),
            ('Spl', ['Splice', 'split', 'splitlines']), ('split', ['split', 'splitlines']), ('strip', []), ('x', []),
        ):
            self.assertEqual([offer.name for offer in match(offers, word)], expected, word)
        self.assertEqual(len(match([Offer(f'a{number}') for number in range(999)], 'a')), MOST)


class CompletionTests(ServedCase):
    def open(self, vim=True, text=''):
        driver = self.start(text, vim=vim)
        self.editor, self.suggestions = driver.editor, driver.editor.suggestions
        wait(lambda: self.server.state == 'ready')
        if vim:
            driver.type('i')
        return driver

    def find_names(self):
        rows = range(self.suggestions.count()) if self.suggestions.isVisible() else ()
        return [self.suggestions.item(row).text() for row in rows]

    def type(self, driver, keys, *names):
        """Type until the list shows just these names."""
        driver.type(keys)
        wait(lambda: self.find_names() == list(names), what=f'{keys} offering {names}')

    def in_both(self, check):
        for vim in (True, False):
            with self.subTest(vim=vim):
                check(self.open(vim))

    def test_names_after_a_dot_are_narrowed_and_taken(self):
        def check(driver):
            self.type(driver, 'text.', 'split', 'Splice', 'splitlines', 'strip')
            self.type(driver, 'spl', 'split', 'splitlines', 'Splice')
            self.assertEqual(self.suggestions.currentRow(), 0)
            self.assertEqual(driver.type('<Tab>'), 'text.split\n')
            self.assertEqual(driver.type('()'), 'text.split()\n')
            self.assertEqual(self.find_names(), [])

        self.in_both(check)

    def test_a_word_is_completed_after_two_letters(self):
        def check(driver):
            driver.type('s')
            self.assertEqual(self.server.waiting, {})
            self.type(driver, 't', 'strip')
            self.type(driver, 'r<BS>', 'strip')
            self.type(driver, 'x')
            self.assertEqual(driver.type(' 12'), 'stx 12\n')
            self.assertEqual(self.server.waiting, {})  # A number is not the start of a name.

        self.in_both(check)

    def test_enter_is_a_new_line_until_someone_has_moved_in_the_list(self):
        def check(driver):
            self.type(driver, 'a.', 'split', 'Splice', 'splitlines', 'strip')
            self.assertEqual(driver.type('<CR>'), 'a.\n\n')
            self.type(driver, 'b.', 'split', 'Splice', 'splitlines', 'strip')
            for keys, row in (
                ('<Down>', 1), ('<C-n>', 2), ('<Up>', 1), ('<C-p><C-p>', 3), ('<Down>', 0), ('<Down>', 1),
            ):
                driver.type(keys)
                self.assertEqual(self.suggestions.currentRow(), row)
            self.assertEqual(driver.type('<CR>'), 'a.\nb.Splice\n')

        self.in_both(check)

    def test_the_capitals_of_the_name_win(self):
        def check(driver):
            self.type(driver, 'a.spli', 'split', 'splitlines', 'Splice')
            driver.type('<Up>')
            self.assertEqual(driver.type('<C-y>'), 'a.Splice\n')

        self.in_both(check)

    def test_a_name_is_taken_with_the_mouse(self):
        def check(driver):
            self.type(driver, 'a.', 'split', 'Splice', 'splitlines', 'strip')
            area = self.suggestions.visualItemRect(self.suggestions.item(3))
            QTest.mouseClick(self.suggestions.viewport(), Qt.LeftButton, pos=area.center() - QPoint(5, 0))
            driver.settle()
            self.assertEqual(self.editor.text(), 'a.strip\n')
            self.assertTrue(driver.surface.hasFocus())

        self.in_both(check)

    def test_escape(self):
        driver = self.open()
        self.type(driver, 'a.', 'split', 'Splice', 'splitlines', 'strip')
        driver.type('<Esc>')
        self.assertEqual((self.find_names(), self.editor.vim_mode), ([], 'NORMAL'))
        driver = self.open(vim=False)
        self.type(driver, 'a.', 'split', 'Splice', 'splitlines', 'strip')
        driver.type('<Esc>')
        self.assertEqual(self.find_names(), [])

    def test_it_goes_away_when_the_caret_goes_elsewhere(self):
        def check(driver):
            for keys in ('<Left>', '<Home>', ' ', '<BS>'):
                self.type(driver, 'a.', 'split', 'Splice', 'splitlines', 'strip')
                driver.type(keys)
                self.assertEqual(self.find_names(), [], keys)
                driver.type('<End><CR>')

        self.in_both(check)

    def test_an_answer_that_comes_too_late_is_ignored(self):
        def check(driver):
            answers, self.editor.completer.ask = [], lambda row, column, done: answers.append(done)
            driver.type('a.')
            driver.type('b = 1')
            answers[0]({'items': NAMES})
            self.assertEqual(self.find_names(), [])

        self.in_both(check)

    def test_it_can_be_asked_for(self):
        def check(driver):
            self.type(driver, 's<C-Space>', 'split', 'splitlines', 'strip', 'Splice')
            driver.type('<Tab>')
            self.assertEqual(self.editor.text(), 'split\n')

        self.in_both(check)

    def test_vim_undoes_and_repeats_a_taken_name_with_what_was_typed(self):
        driver = self.open(text='x\n')
        self.type(driver, 'a.st', 'strip')
        self.assertEqual(driver.type('<Tab>()<Esc>'), 'a.strip()x\n')
        self.assertEqual(driver.type('$.'), 'a.strip()a.strip()x\n')
        self.assertEqual(driver.type('uu'), 'x\n')

    def test_no_names_in_normal_mode_or_where_nothing_can_be_written(self):
        driver = self.open()
        asked, self.editor.completer.ask = [], lambda *place: asked.append(place)
        driver.type('<Esc><C-Space>')
        self.assertEqual(asked, [])
        driver.type('i<C-Space>')
        self.assertEqual(len(asked), 1)
        self.editor.set_read_only(True)
        driver.type('<C-Space>')
        self.assertEqual(len(asked), 1)


class NativeListTests(EditorCase):
    """The lists that Neovim makes itself. They need no language server."""

    def setUp(self):
        super().setUp()
        if self.services.vim_problem:
            self.skipTest(self.services.vim_problem)
        self.driver = self.start('apple\napricot\n', 'text')
        self.suggestions = self.driver.editor.suggestions

    def find_names(self):
        return [self.suggestions.item(row).text() for row in range(self.suggestions.count())]

    def test_words_of_the_text(self):
        self.driver.type('Goap<C-n>')
        self.assertEqual((self.find_names(), self.suggestions.currentRow()), (['apple', 'apricot'], 0))
        self.assertTrue(self.suggestions.isVisible())
        self.assertEqual(self.driver.type('<C-n>'), 'apple\napricot\napricot\n')
        self.assertEqual(self.suggestions.currentRow(), 1)
        self.driver.type('<C-y>')
        self.assertFalse(self.suggestions.isVisible())

    def test_commands(self):
        self.driver.type(':se<Tab>')
        self.assertIn('set', self.find_names())
        strip = self.driver.editor.strip
        self.assertLessEqual(self.suggestions.geometry().bottom(), strip.y() + strip.height())
        self.assertEqual(strip.line.before[:3], ':se')
        self.driver.type('<Esc>')
        self.assertFalse(self.suggestions.isVisible())


@needs_pyright
class PyrightTests(EditorCase):
    def test_real_names(self):
        self.services.language_server.state = 'stopped'
        driver = self.start('words = "a b".split()\n')
        wait(lambda: driver.editor.checker.state == 'ready', 30)
        driver.type('o' if driver.editor.vim else '<Down>')
        driver.type('words.ap')
        wait(lambda: driver.editor.suggestions.isVisible())
        self.assertEqual(driver.type('<Tab>'), 'words = "a b".split()\nwords.append\n')


if __name__ == '__main__':
    unittest.main()
