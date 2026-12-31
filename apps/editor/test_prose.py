"""Vim keys on long, wrapped paragraphs, such as those of a prompt. A Neovim of its own tells what is right."""
import operator
import random
import re
import unittest

from .testing import VimCase
from .columns import measure
from .drive import wait
from .test_viewport import Reference

SENTENCES = (
    'The harvest came in late this year, and nobody could say why. ', 'She asked: “Is it ready — or not?” ',
    'Keep names, numbers and quotes exactly as they are. ', 'Ein Käfer krabbelte über die Straße. ',
    '木の下で猫が寝ている。', 'It cost 1,250 euros; that is 30% more than before. ',
    'Voilà 🪐 the end of it, e\u0301tude included. ',
)
EDITING = (
    'dw', '3dw', 'cwnew<Esc>', '3cwnew words<Esc>', 'dd', 'D', 'C, and so on.<Esc>', 'x', '5x', 'p', 'P', '"ayiw',
    '"ap', 'yy', 'u', 'u', '<C-r>',
    '.', '3.', 'das', 'cisA new sentence. <Esc>', 'dap', 'yap}p', 'di“', 'ci"x<Esc>', '~', 'gUiw', 'g~~', 'J', 'gJ',
    'oAdded.<Esc>',
    'O- item<CR>another<Esc>', 'A more<Esc>', 'I> <Esc>', 'Rreplaced<Esc>', 'i<CR><Esc>', 'ea, too<Esc>', 'rx',
    '2sab<Esc>', '>>', '<lt><lt>',
    'v3wd', 'vasy', 'v)cnew. <Esc>', 'viwp', 'vjJ', 'Vjd', 'V~', 'Vjyp', '<C-v>2jd', '<C-v>2jIab <Esc>',
    '<C-v>3j$Aend<Esc>', '<C-v>jl2lcxy<Esc>',
    '<C-v>jlrz', '<C-v>GA!<Esc>', 'gv~', 'vipgu', 'qqea!<Esc>jq', '3@q', '@@', 'qwciwX<Esc>wq', '2@w', 'majd`a',
    "mbkd'b",
    'w', 'b', 'e', '5w', '3b', ')', '(', '}', '{', '$', '0', '^', 'G', 'gg', 'j', 'k', '2j', '9l', '4h', 'fe', 'te',
    'Fa', ';', ',', '2;', '%', '50|',
    '/the<CR>', '?a<CR>', 'n', 'N', '2n', '*', '#', 'd/e<CR>', 'c/a<CR>Z<Esc>', 'dn', 'gnd', 'cgnnew<Esc>',
    '/end/e<CR>',
    ':s/e/E/<CR>', ':s/a/&&/g<CR>', ':&&<CR>', ':%s/  / /ge<CR>', ':.,+1j<CR>', ':g/item/m0<CR>', ':v/e/d<CR>',
    ':t.<CR>', ':norm! wdw<CR>', ':sort<CR>',
)


def build_prose(size=7000):
    choice, paragraphs = random.Random(4), []
    while len('\n\n'.join(paragraphs)) < size:
        paragraphs.append(''.join(choice.choices(SENTENCES, k=choice.randrange(4, 16))).strip())
    return '\n\n'.join(paragraphs) + '\n'


class ProseTests(VimCase):
    def setUp(self):
        super().setUp()
        self.text = build_prose()
        self.driver = self.start(self.text, 'text', size=(700, 500))
        self.editor, self.surface, self.view = self.driver.editor, self.driver.surface, self.driver.surface.view

    def make_reference(self):
        reference = Reference(self.text.rstrip('\n').split('\n'), 20)
        self.addCleanup(reference.stop)
        reference.ask('vim.o.autoindent = true return true')
        return reference

    def find_matches(self, pattern):
        """Where a pattern matches in the lines that are on screen, and what is marked there."""
        first, last = self.view.find_shown()
        lines = self.surface.text.lines
        expected = {}
        for row in range(first, last):
            text = lines[row]
            starts = [tuple(measure(text[:end]) for end in match.span()) for match in re.finditer(pattern, text)]
            if starts:
                expected[row] = starts
        return expected, {row: found for row, found in self.surface.matches.items() if first <= row < last}

    def wait_for_matches(self, pattern):
        """They come a moment after the view has moved."""
        wait(lambda: operator.eq(*self.find_matches(pattern)), what=f'marking {pattern}')
        expected, _ = self.find_matches(pattern)
        self.assertTrue(expected)
        return expected

    def test_it_is_long_and_wrapped(self):
        self.assertGreaterEqual(len(self.text), 7000)
        self.assertTrue(self.view.wraps)
        self.assertGreater(self.surface.document().firstBlock().layout().lineCount(), 3)

    def test_every_command_does_what_it_does_in_neovim(self):
        reference, choice, done = self.make_reference(), random.Random(8), []
        for turn in range(600):
            done.append(choice.choice(EDITING))
            self.driver.type(done[-1])
            self.assertEqual((self.surface.text.lines, self.driver.place), reference.read_after(done[-1]), done[-6:])
            if turn % 60 == 59:  # Much has been deleted by now.
                for keys in (':undo 0<CR>', 'gg'):
                    self.driver.type(keys)
                    reference.type(keys)
        self.assertEqual(self.session_troubles(), ([], []))

    def session_troubles(self):
        return self.driver.session.neovim.complaints, self.driver.session.restarts

    def test_every_match_on_screen_is_marked(self):
        for keys in ('/e the<BS><BS><BS><BS>', '<CR>', 'n', '5n', 'N', '20n', '<C-f>', '3<C-e>', 'dd', 'u', 'G', 'gg'):
            self.driver.type(keys)
            self.wait_for_matches('e(?!\u0301)')  # To Vim, an e with an accent is another letter.
        self.driver.type('/猫<CR>')
        row, column = self.driver.place
        self.assertEqual(column, self.wait_for_matches('猫')[row][0][0])
        self.assertEqual(self.surface.marks['found'][0].cursor.selectedText(), '猫')
        self.driver.type(':noh<CR>')
        self.assertEqual((self.surface.matches, self.surface.marks['found']), ({}, []))

    def test_scrolling_after_the_wheel(self):
        bar = self.surface.verticalScrollBar()
        for turn in range(12):
            bar.setValue(bar.value() + 5)
            self.driver.settle()
            before = bar.value()
            for keys, moved in (('<C-e>', 1), ('<C-y>', 0), ('3<C-e>', 3), ('3<C-y>', 0)):
                self.driver.type(keys)
                self.assertEqual(bar.value(), before + moved, (turn, keys))
            self.driver.type('zz')
            y, height = self.view.find_y(self.view.find_row(*self.driver.place))
            from_the_middle = y + height / 2 - self.surface.viewport().height() / 2
            self.assertTrue(-1.5 * height < from_the_middle <= 0 or bar.value() == 0, (turn, from_the_middle))
            bar.setValue(before)
            self.driver.settle()

    def test_replacing_with_questions(self):
        reference = self.make_reference()
        self.driver.type(':%s/the/THE/gc<CR>')
        reference.type(':%s/the/THE/gc<CR>')
        shown = []
        for key in 'ynyynlx':
            if key != 'x':
                self.assertEqual(self.editor.vim_mode, 'COMMAND')
                self.assertIn('replace with THE', self.editor.strip.line.before)
            shown.append(self.driver.type(key))
        lines, place = reference.read_after('ynyynlx')
        self.assertEqual((self.surface.text.lines, self.driver.place), (lines, place))
        self.assertEqual(shown[0].count('THE'), 1)
        self.assertEqual(shown[3].count('THE'), 3)

    def test_a_block_over_wrapped_lines_is_shown_where_it_is(self):
        self.driver.type('4l<C-v>2jl')
        marks = [(mark.cursor.selectionStart(), mark.cursor.selectionEnd()) for mark in self.surface.marks['block']]
        starts = [self.surface.text.find_position(row, 4) for row in (0, 2)]  # The line between is empty.
        self.assertEqual([start for start, end in marks if end > start], starts)
        self.assertEqual({end - start for start, end in marks if end > start}, {2})
        self.driver.type('I__<Esc>')
        lines = self.surface.text.lines
        self.assertEqual((lines[0][4:6], lines[1], lines[2][4:6]), ('__', '', '__'))

    def test_a_long_repeat_does_not_hold_up_the_window(self):
        self.driver.type('qqI<C-v>u2022 <Esc>}jq')
        self.driver.press('99@q')
        wait(lambda: self.driver.session.is_settled)
        self.assertEqual(sum(line.startswith('• ') for line in self.surface.text.lines), self.text.count('\n\n') + 1)


if __name__ == '__main__':
    unittest.main()
