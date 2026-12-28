"""Scrolling: the same as in a real Neovim window, and by rows of the eye where lines are wrapped."""
import random
import unittest

from .testing import VimCase
from .columns import to_column
from .drive import wait
from .neovim import Neovim

SCROLLING = (
    '<C-d>', '<C-u>', '3<C-d>', '<C-e>', '<C-y>', '3<C-e>', '4<C-y>', '<C-f>', '<C-b>', '2<C-f>', '2<C-b>',
    'zz', 'zt', 'zb', 'z.', 'z-', '50zt', '90zz', '60zb', 'H', 'M', 'L', '3H', '4L',
    'j', 'k', '5j', '12k', '20j', '15k', '10k', '11k', '21j', '22j', '40j', 'gj', '3gk', 'G', 'gg', '37G', '100G',
    '199G',
    '$', '0', 'g$', 'g0', 'g^', 'w', 'b', '}', '{', '/line 1<CR>', 'n', 'N',
)
EDITING = ('dd', '3dd', 'p', '5p', 'P', 'u', '<C-r>', 'onew<Esc>', 'Otop<Esc>', 'J', 'yy', 'dG', 'x', 'd3k')


class Reference(Neovim):
    """A Neovim that shows a text in a window of its own."""

    def __init__(self, lines, height):
        self.SCREEN = 200, height
        super().__init__({})
        self.ask('vim.o.laststatus, vim.o.cmdheight, vim.o.wrap, vim.o.mouse = 0, 0, false, "" '
                 'vim.o.expandtab, vim.o.shiftwidth, vim.o.softtabstop = true, 2, 2 '
                 'vim.bo.undolevels = -1 vim.api.nvim_buf_set_lines(0, 0, -1, false, ...) vim.bo.undolevels = 1000 '
                 'return true', lines)
        assert self.ask('return vim.api.nvim_win_get_height(0)') == height

    def _load(self, _):
        """Without our half of the editor."""

    def ask(self, code, *arguments):
        answers = []
        self.run(code, *arguments, done=answers.append)
        wait(lambda: answers)
        return answers[0]

    def look_after(self, keys):
        """The top line and the place of the cursor after some keys."""
        self.type(keys)
        return tuple(self.ask('local view = vim.fn.winsaveview() return {view.topline - 1, view.lnum - 1, view.col}'))

    def read_after(self, keys):
        """The text, and the place of the cursor in it, after some keys."""
        self.type(keys)
        lines, (row, byte) = self.ask(
            'return {vim.api.nvim_buf_get_lines(0, 0, -1, false), vim.api.nvim_win_get_cursor(0)}')
        return lines, (row - 1, to_column(lines[row - 1], byte))


class ViewportTests(VimCase):
    def compare(self, spare_pixels, turns):
        """Press the same keys in both. Below the last row that fits are so many pixels of the next one."""
        lines = ['    ' * (row % 3) + f'line {row} ' + 'word ' * (row % 7) if row % 11 else '' for row in range(200)]
        ours = self.start('\n'.join(lines) + '\n', 'text', size=(900, 460), wrap=False)
        view, room = ours.surface.view, ours.surface.viewport().height()
        ours.editor.resize(900, round(460 - room % view.find_top().line.height() + spare_pixels))
        ours.settle()
        reference = Reference(lines, view.count_page())
        self.addCleanup(reference.stop)
        choice, done = random.Random(5), []
        for _ in range(turns):
            done.append(choice.choice(SCROLLING if choice.random() < .8 else EDITING))
            ours.type(done[-1])
            self.assertEqual((ours.top, *ours.place), reference.look_after(done[-1]), done[-5:])
        self.assertEqual(reference.complaints, [])

    def test_the_same_as_neovim(self):
        self.compare(9, 700)

    def test_the_same_when_the_rows_fit_exactly_or_almost(self):
        for spare_pixels in (0, 1, 21):
            with self.subTest(spare_pixels=spare_pixels):
                self.compare(spare_pixels, 120)


class WrappedTests(VimCase):
    """Without a reference, because Neovim breaks lines after so many characters and not between words."""

    def setUp(self):
        super().setUp()
        self.driver = self.start('\n'.join(f'{number}. ' + 'some words of prose ' * 20 for number in range(30)), 'text')
        self.view = self.driver.surface.view

    def find_row(self):
        """The row of the eye on which the cursor is, counted from the start of the text."""
        row = self.view.find_row(*self.driver.place)
        return row.block.firstLineNumber() + row.index

    def find_top_row(self):
        return self.driver.surface.verticalScrollBar().value()

    def test_gj_and_gk_go_by_rows_and_keep_their_place(self):
        self.driver.type('20l')
        for keys, expected in (('gj', 1), ('gj', 2), ('3gj', 5), ('gk', 4), ('4gk', 0)):
            self.driver.type(keys)
            self.assertEqual(self.find_row(), expected)
        self.assertEqual(self.driver.place, (0, 20))

    def test_j_goes_by_lines(self):
        self.driver.type('j')
        self.assertEqual(self.driver.place, (1, 0))

    def test_scrolling_goes_by_rows(self):
        for keys, expected in (('<C-e>', 1), ('4<C-e>', 5), ('2<C-y>', 3), ('9<C-y>', 0)):
            self.driver.type(keys)
            self.assertEqual(self.find_top_row(), expected)
        page = self.view.count_page()
        self.driver.type('<C-d>')
        self.assertEqual((self.find_top_row(), self.find_row()), (page // 2, 5 + page // 2))

    def test_the_cursor_is_always_in_sight(self):
        choice = random.Random(3)
        for _ in range(300):
            keys = choice.choice((
                'gj', 'gk', '9gj', '7gk', 'j', 'k', 'w', '30w', 'b', '$', '0', '<C-d>', '<C-u>', '<C-e>', '<C-y>',
                '<C-f>', '<C-b>', 'zz', 'zt', 'zb', 'H', 'M', 'L', 'G', 'gg', '15G', 'g$', 'g0'))
            self.driver.type(keys)
            top, page = self.find_top_row(), self.view.count_page()
            self.assertTrue(top <= self.find_row() < top + page, (keys, top, self.find_row(), page))

    def test_zz_puts_the_row_in_the_middle(self):
        self.driver.type('15G3gjzz')
        self.assertEqual(self.find_row() - self.find_top_row(), (self.view.count_page() - 1) // 2)
        self.driver.type('zt')
        self.assertEqual(self.find_row(), self.find_top_row())
        self.driver.type('zb')
        self.assertEqual(self.find_row() - self.find_top_row(), self.view.count_page() - 1)

    def test_a_wheel_takes_the_cursor_along(self):
        bar = self.driver.surface.verticalScrollBar()
        for _ in range(14):
            bar.setValue(bar.value() + 3)
            self.driver.let_work()
        self.driver.settle()
        self.assertEqual((self.find_top_row(), self.find_row()), (42, 42))
        for keys, top in (('<C-e>', 43), ('<C-y>', 42), ('<C-y>', 41)):
            self.driver.type(keys)
            self.assertEqual(self.find_top_row(), top)
        bar.setValue(0)
        self.driver.settle()
        self.assertEqual((self.find_top_row(), self.find_row()), (0, self.view.count_page() - 1))

    def test_the_view_does_not_jump_back_while_someone_scrolls(self):
        bar, tops = self.driver.surface.verticalScrollBar(), []
        for _ in range(60):
            bar.setValue(bar.value() + 3)
            self.driver.let_work()
            tops.append(self.find_top_row())
        self.driver.settle()
        self.assertEqual(tops, sorted(tops))
        self.assertEqual(self.find_top_row(), tops[-1])
        self.assertGreater(tops[-1], 100)

    def test_a_far_jump_with_the_scroll_bar(self):
        self.driver.surface.verticalScrollBar().setValue(40)
        top = self.view.find_top().number
        self.assertGreater(top, 5)
        self.driver.settle()
        self.assertEqual((self.view.find_top().number, self.driver.place[0]), (top, top))

    def test_deleting_to_the_end_of_the_row(self):
        end = self.view.find_row(0, 0).line.textLength()
        text = self.driver.type('dg$')
        self.assertEqual(text.split('\n')[0], ('0. ' + 'some words of prose ' * 20)[end:])


if __name__ == '__main__':
    unittest.main()
