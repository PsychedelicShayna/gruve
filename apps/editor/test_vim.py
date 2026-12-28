"""Vim keys do what they do in Vim, and what is on screen is always the text that Neovim has."""
import random
import unittest

from .testing import VimCase
from .drive import wait

CODE = '''def tidy(text):
    words = text.split()
    return ' '.join(words)

# the end
'''


class CommandTests(VimCase):
    def check(self, cases):
        """Each case is the text before, the keys, the text after and, if it matters, the place of the cursor."""
        driver = self.start(language='text')
        for before, keys, after, *place in cases:
            with self.subTest(keys=keys):
                driver.editor.open(before, 'text')
                self.assertEqual(driver.type(keys), after)
                self.assertEqual(driver.editor.vim_mode, 'NORMAL')
                self.assertEqual([driver.place], place or [driver.place])

    def test_operators_counts_and_motions(self):
        self.check((
            ('one two three four\n', 'cwnew<Esc>', 'new two three four\n', (0, 2)),
            ('one two three four\n', '3cwnew<Esc>', 'new four\n'),
            ('one two three four\n', 'c3wnew<Esc>', 'new four\n'),
            ('one two three four\n', 'wD', 'one \n', (0, 3)),
            ('one two three four\n', 'wCnew<Esc>', 'one new\n'),
            ('one two three four\n', '2dw', 'three four\n'),
            ('a\nb\nc\nd\n', '3dd', 'd\n', (0, 0)),
            ('a\nb\nc\nd\n', 'jdG', 'a\n'),
            ('a\nb\nc\nd\n', '2Jx', 'ab\nc\nd\n'),
            ('one, two, three\n', 'f,x;x', 'one two three\n'),
            ('one, two, three\n', '2f,D', 'one, two\n'),
            ('one, two, three\n', '$F,x,', 'one, two three\n'),
            ('one, two, three\n', 'dt,', ', two, three\n'),
            ('x = call(a, [b], "c d")\n', 'f[di[', 'x = call(a, [], "c d")\n'),
            ('x = call(a, [b], "c d")\n', 'f"ci"new<Esc>', 'x = call(a, [b], "new")\n'),
            ('x = call(a, [b], "c d")\n', 'fadib', 'x = call()\n'),
            ('one two\n', 'wdiw', 'one \n'), ('one two three\n', 'wdaw', 'one three\n'),
            ('(a (b) c)\n', '%x', '(a (b) c\n'),
            ('a\n\nb\nc\n\nd\n', '}d}', 'a\n\nd\n'),
            ('aXb\n', '~l~', 'AXB\n'), ('one two\n', 'gUiw', 'ONE two\n'), ('abc\n', '3rx', 'xxx\n'),
            ('v7 v9\n', '5<C-a>', 'v12 v9\n'), ('a b\n', 'xp', ' ab\n'),
        ))

    def test_repeating_undoing_registers_and_macros(self):
        self.check((
            ('a a a a\n', 'cwb<Esc>w.w.', 'b b b a\n'),
            ('a\n', 'xiabc<Esc>u', ''), ('a\n', 'xiabc<Esc>uu', 'a\n'), ('a\n', 'xiabc<Esc>uu<C-r>', ''),
            ('a\nb\n', '"ayyj"byy"ap"bp', 'a\nb\na\nb\n'), ('a\nb\n', 'yyjp', 'a\nb\na\n'),
            ('a\nb\nc\nd\n', 'qqA!<Esc>jq2@q@@', 'a!\nb!\nc!\nd!\n'),
            ('a\nb\nc\n', 'majjd`a', 'c\n'), ('a\nb\nc\n', "jmbggd'b", 'c\n'),
        ))

    def test_searching(self):
        self.check((
            ('one two one two\n', '/two<CR>x', 'one wo one two\n'),
            ('one two one two\n', '/two<CR>nx', 'one two one wo\n'),
            ('one two one two\n', '/two<CR>nNx', 'one wo one two\n'),
            ('one two one two\n', '$?one<CR>x', 'one two ne two\n'),
            ('one two one two\n', '*x', 'one two ne two\n'), ('one two one two\n', 'd/two<CR>', 'two one two\n'),
            ('one Two\n', '/two\\c<CR>x', 'one wo\n'), ('a1b22\n', '/\\d\\+$<CR>D', 'a1b\n'),
            ('one two\n', '/tw<BS>w<Esc>x', 'ne two\n'), ('one two\n', '/two/e<CR>x', 'one tw\n'),
        ))

    def test_selecting(self):
        self.check((
            ('one two three\n', 'vee"zd', ' three\n'), ('a\nb\nc\n', 'Vjd', 'c\n'),
            ('a\nb\nc\n', 'Vjy<Esc>Gp', 'a\nb\nc\na\nb\n'),
            ('abc\nabc\nabc\n', '<C-v>jjIx<Esc>', 'xabc\nxabc\nxabc\n'),
            ('abc\na\nabc\n', '<C-v>jj$Ax<Esc>', 'abcx\nax\nabcx\n'),
            ('abc\nabc\nabc\n', 'l<C-v>jjd', 'ac\nac\nac\n'), ('abc\nabc\n', '<C-v>jlcx<Esc>', 'xc\nxc\n'),
            ('0\n0\n0\n', 'VGg<C-a>', '1\n2\n3\n'), ('one two\n', 'wviwgvU', 'one TWO\n'), ('a b\n', 'vlloU', 'A B\n'),
        ))

    def test_commands(self):
        self.check((
            ('a a\na a\n', ':%s/a/b/g<CR>', 'b b\nb b\n'), ('a\nb\na\n', ':g/a/d<CR>', 'b\n'),
            ('c\na\nb\n', ':sort<CR>', 'a\nb\nc\n'),
            ('a\nb\nc\n', ':2,3d<CR>', 'a\n'), ('a\nb\nc\n', ':2<CR>x', 'a\n\nc\n'),
            ('a\nb\n', ':%norm Ax<CR>', 'ax\nbx\n'),
            ('b\na\n', ':%!sort<CR>', 'a\nb\n'), ('one two\n', 'wi<C-r>=2*21<CR> <Esc>', 'one 42 two\n'),
        ))

    def test_letters_beyond_ascii(self):
        self.check((
            ('é漢🪐 e\u0301x\n', 'x', '漢🪐 e\u0301x\n'), ('é漢🪐 e\u0301x\n', 'lx', 'é🪐 e\u0301x\n'),
            ('é漢🪐 e\u0301x\n', 'f lx', 'é漢🪐 x\n'),
            ('é漢🪐 e\u0301x\n', '$i🎙️<Esc>', 'é漢🪐 e\u0301🎙️x\n'), ('é漢🪐 b\n', '/b<CR>x', 'é漢🪐 \n', (0, 4)),
            ('é漢🪐\né漢🪐\n', 'l<C-v>jd', 'é🪐\né🪐\n'), ('ÀÉ\n', 'g~~', 'àé\n'),
        ))

    def test_python_is_indented(self):
        driver = self.start(CODE)
        self.assertIn('def tidy(text):\n    if text:\n        pass\n    words', driver.type('oif text:<CR>pass<Esc>'))
        driver.type('Go<CR>def f(<CR>a,<Esc>')
        self.assertTrue(driver.editor.text().endswith('\ndef f(\n    a,\n'))
        self.assertIn('\n# def tidy(text):\n', '\n' + driver.type('gggcc'))


class MirrorTests(VimCase):
    KEYS = (
        'x', 'dw', 'dd', '3dd', 'D', 'p', 'P', '3p', 'u', '<C-r>', 'J', 'yy', 'yiw', 'V3jy', 'ggVGy', 'xp', 'ddp', '.',
        'ciwé🪐<Esc>', 'oa\u2028b<Esc>', 'O<Tab>c<CR>d<Esc>', 'A end<Esc>', 'I<C-v>u0301<Esc>', 'Rxyz<Esc>',
        'i<CR><Esc>', 's<CR><CR><Esc>',
        '<C-v>3jd', '<C-v>2jIab<Esc>', '<C-v>j$Az<Esc>', 'Vjd', 'VjJ', '>>', '<lt><lt>', '=G', 'gUU', '~',
        'gg', 'G', 'j', 'k', '7j', 'w', '3w', 'b', '$', '0', '}', '{', 'zz', '<C-d>', '<C-u>', '%', '*', 'gg*',
        '`.', 'qaA+<Esc>jq', '3@a',
        ':%s/e/\\r/<CR>', ':g/^$/d<CR>', ':.,+2t.<CR>', ':m0<CR>', ':sort<CR>', ':g/a/norm Az<CR>', ':%j<CR>',
        'ggdG', 'gqG',
        ':earlier 3<CR>', ':later 2<CR>', 'iv\x7f<Esc>', '100ia b <Esc>', '20o<Esc>', 'dgg', 'gJ', 'g??', 'guG',
        '2yyG5p', 'itab\there<Esc>',
    )

    def test_the_screen_has_what_neovim_has(self):
        prose = '# é\n\nsome *prose* — “here” 🪐\n\n- a\n- b\r\n'
        for language, text in ('python', CODE * 4), ('markdown', prose * 8):
            driver, choice, done = self.start(text, language), random.Random(11), []
            for turn in range(350):
                done.append(choice.choice(self.KEYS))
                driver.type(done[-1])
                if turn % 5 == 4:
                    answers = []
                    driver.editor.read(answers.append)
                    wait(lambda: answers)
                    self.assertIsNotNone(answers[0], done[-6:])
                    self.assertEqual(driver.surface.document().blockCount(), len(driver.surface.text.lines))
                if len(driver.editor.text()) > 40_000:
                    driver.type('gg30jdG')
            self.assertEqual(driver.said.count('Vim stopped.'), 0)


class HostTests(VimCase):
    """What Vim cannot do itself reaches the window, or is refused in words."""

    def setUp(self):
        super().setUp()
        self.driver = self.start(CODE, name='tidy.py')
        self.heard = []
        self.driver.editor.save_requested.connect(lambda: self.heard.append('save'))
        self.driver.editor.close_requested.connect(lambda discard: self.heard.append('discard' if discard else 'close'))

    def test_saving_and_closing(self):
        for keys, expected in (
            (':w<CR>', ['save']), (':update<CR>', []), ('x:update<CR>', ['save']), (':q<CR>', ['close']),
            (':q!<CR>', ['discard']),
            (':wq<CR>', ['save', 'close']), ('x:x<CR>', ['save', 'close']), ('ZZ', ['save', 'close']),
            ('ZQ', ['discard']),
            (':wqa<CR>', ['save', 'close']), (':qa!<CR>', ['discard']), (':w tidy.py<CR>', ['save']),
        ):
            with self.subTest(keys=keys):
                self.heard.clear()
                self.driver.type(keys)
                self.assertEqual(self.heard, expected)
        self.assertTrue(self.driver.type('u').startswith('ef tidy'))  # Nothing of it ended Neovim, or what it knows.

    def test_a_save_comes_after_every_key_before_it(self):
        texts = []
        self.driver.editor.save_requested.connect(lambda: texts.append(self.driver.editor.text()))
        self.driver.press('ggdGinew<Esc>:w<CR>ggdG')
        self.driver.settle()
        self.assertEqual(texts, ['new\n'])

    def test_what_makes_no_sense_here_is_refused_and_changes_nothing(self):
        for keys in (
            ':e other.py<CR>', ':enew<CR>', ':split<CR>', ':vsplit<CR>', ':tabnew<CR>', ':help<CR>',
            ':terminal<CR>', ':bd!<CR>', ':ls!<CR>', '<C-w>s', '<C-w>3<C-w>', '<C-w>gf', 'gf', 'K', 'gt', '<C-z>',
            'q:', 'gQ', 'zfap', 'zfj', 'Vzf', 'zc', ':w other.py<CR>', ':e tidy.py<CR>', ':only<CR>', ':bnext<CR>',
        ):
            with self.subTest(keys=keys):
                self.driver.said.clear()
                self.driver.press(keys)
                self.driver.settle()
                wait(lambda: self.driver.said or keys in (':only<CR>', ':bnext<CR>'))
                self.driver.settle()
                self.assertEqual(self.driver.editor.text(), CODE)
                self.assertEqual(self.driver.editor.vim_mode, 'NORMAL')
        self.assertEqual(self.heard, [])
        self.assertEqual(self.driver.type('dd'), CODE.partition('\n')[2])

    def test_going_back_to_what_was_saved(self):
        self.driver.type('dd')
        self.driver.type(':e!<CR>')
        wait(lambda: self.driver.editor.text() == CODE)
        self.driver.settle()
        self.assertFalse(self.driver.editor.modified)
        self.assertNotEqual(self.driver.type('x'), CODE)

    def test_no_file_can_be_reached(self):
        self.assertEqual(self.driver.type(':r /etc/passwd<CR>'), CODE)
        self.assertEqual(self.driver.type(':r ~/.bashrc<CR>'), CODE)
        self.driver.type(':!ls /home /etc<CR>')
        self.assertIn('No such file', ''.join(self.driver.said))

    def test_keys_typed_before_neovim_is_there_are_not_lost(self):
        self.driver.editor.open('one two\n', 'text')
        self.driver.press('dwA!<Esc>')
        self.assertEqual(self.driver.editor.text(), 'one two\n')
        self.driver.settle()
        self.assertEqual(self.driver.editor.text(), 'two!\n')

    def test_options_reach_the_window(self):
        gutter, view = self.driver.surface.gutter, self.driver.surface.view
        self.driver.type(':set wrap relativenumber<CR>')
        self.assertTrue(view.wraps and gutter.relative)
        self.driver.type(':set nowrap nonumber norelativenumber<CR>')
        self.assertFalse(view.wraps or gutter.relative or gutter.numbered)

    def test_the_command_line_shows_what_is_typed(self):
        strip = self.driver.editor.strip
        self.driver.type('/tid<BS>')
        self.assertEqual((strip.line.typing, strip.line.before, self.driver.editor.vim_mode), (True, '/ti', 'COMMAND'))
        self.driver.type('<Left>')
        self.assertEqual((strip.line.before, strip.line.after), ('/t', 'i'))
        self.driver.type('<Esc>')
        self.assertEqual((strip.line.typing, self.driver.editor.vim_mode), (False, 'NORMAL'))
        self.driver.type('/nowhere<CR>')
        self.assertIn('E486', strip.line.message)

    def test_a_macro_that_is_recorded_is_shown(self):
        self.driver.type('qa')
        self.assertIn('@a', self.driver.editor.strip.line.message)
        self.driver.type('q')
        self.assertNotIn('@a', self.driver.editor.strip.line.message)

    def test_a_long_message_goes_away_with_the_next_key(self):
        self.driver.type(':reg<CR>')
        self.assertTrue(self.driver.editor.output.isVisible())
        self.driver.type('j')
        self.assertFalse(self.driver.editor.output.isVisible())

    def test_confirming_each_replacement(self):
        self.driver.editor.open('a cat, a cat\nand a cat\n', 'text')
        self.driver.type(':%s/cat/elephant/gc<CR>')
        self.assertIn('replace with elephant', self.driver.editor.strip.line.before)
        self.assertEqual(self.driver.place, (0, 2))
        self.assertEqual(self.driver.type('y'), 'a elephant, a cat\nand a cat\n')
        self.assertEqual(self.driver.place, (0, 14))
        self.driver.type('n')
        self.assertEqual(self.driver.type('y'), 'a elephant, a cat\nand a elephant\n')
        self.assertEqual(self.driver.type('u'), 'a cat, a cat\nand a cat\n')


if __name__ == '__main__':
    unittest.main()
