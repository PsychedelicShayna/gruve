"""Whatever happens to Neovim, the window stays quick and the text on screen stays."""
import time
import unittest
from unittest.mock import patch

from .testing import VimCase
from . import neovim, patience, vim
from .drive import Heartbeat, wait
from .processes import running

TEXT = 'one two\nthree\n'
LONGEST_PAUSE = .25  # Seconds, on a computer that has other work too. measure.py tells what it usually is.


class RecoveryTests(VimCase):
    def setUp(self):
        super().setUp()
        self.driver = self.start(TEXT, 'text')
        self.editor, self.session = self.driver.editor, self.driver.session

    def read(self):
        answers = []
        self.editor.read(answers.append)
        wait(lambda: answers, 20)
        return answers[0]

    def test_a_runaway_command_can_be_stopped(self):
        self.driver.press('999999ix<Esc>')
        heartbeat = Heartbeat()
        wait(lambda: self.session.patience.is_busy, 5)
        self.assertIn('Ctrl+C', self.editor.strip.line.message)
        self.assertLess(heartbeat.longest, LONGEST_PAUSE)
        self.driver.press('<C-c>')
        wait(lambda: not self.session.patience.is_busy, 5)
        self.driver.settle()
        self.assertEqual(self.session.restarts, [])
        self.assertEqual(self.read(), self.editor.text())

    def test_one_that_never_ends_is_ended(self):
        """The person did nothing, and Save waits for it. It gets nothing, instead of a wrong text."""
        self.driver.type('dw')
        with patch.multiple(patience, NOTICE=100, DOUBT=100, GIVE_UP=300):
            self.driver.press(':lua while true do end<CR>x')
            heartbeat, before = Heartbeat(), self.session.neovim
            self.assertIsNone(self.read())
            wait(lambda: self.session.neovim is not before and self.session.is_settled)
        self.assertLess(heartbeat.longest, LONGEST_PAUSE)
        self.assertIn('did not answer', self.driver.said[-1])
        self.assertEqual(self.editor.text(), 'two\nthree\n')
        self.assertTrue(self.editor.modified)
        self.assertEqual(self.read(), 'two\nthree\n')
        self.assertEqual(self.driver.type('x'), 'wo\nthree\n')
        wait(lambda: len(running) == 1)

    def test_neovim_dies(self):
        self.driver.type('dw')
        before = self.session.neovim
        before.program.kill()
        wait(lambda: self.session.neovim is not before and self.session.is_settled)
        self.assertEqual(self.driver.type('x'), 'wo\nthree\n')
        self.assertEqual(self.driver.type('u'), 'two\nthree\n')

    def test_what_a_dying_neovim_says_does_not_empty_the_text(self):
        self.session._on_update({'serial': self.session.serial, 'change': [0, 2, []], 'row': 0, 'column': 0,
                                 'rows': 0, 'mode': 'n', 'searching': False})
        self.assertEqual(self.editor.text(), TEXT)

    def test_too_much_memory(self):
        with patch.object(neovim, 'MEMORY', 200 << 20):
            before = self.session.neovim
            self.session._start_again('For this test.')
            wait(lambda: self.session.neovim is not before and self.session.is_settled)
            before = self.session.neovim
            self.driver.press(':lua x = string.rep("x", 2^30)<CR>:lua t = {} for i = 1, 1e9 do t[i] = {} end<CR>')
            wait(lambda: self.session.neovim is not before and self.session.is_settled or self.session.is_settled, 20)
        self.assertEqual(self.editor.text(), TEXT)
        self.assertEqual(self.read(), TEXT)

    def test_it_gives_up_when_that_keeps_happening(self):
        for _ in range(vim.RESTARTS + 1):
            wait(lambda: self.session.is_settled)
            self.session.neovim.program.kill()
            before = self.session.neovim
            wait(lambda: self.session.neovim is not before)
        self.assertFalse(self.editor.vim)
        self.assertIn('Vim keys are off', self.editor.vim_problem)
        self.assertEqual(self.driver.type('new '), 'new ' + TEXT)
        self.assertEqual(self.read(), 'new ' + TEXT)
        self.assertTrue(self.editor.set_vim(True))  # Asked for once more, it tries again.
        self.driver.settle()
        self.assertEqual((self.driver.type('dd'), self.editor.vim_mode), ('three\n', 'NORMAL'))

    def test_a_save_is_refused_while_the_texts_differ(self):
        self.driver.type('i')
        self.editor.mirror.lines[1] = 'not what neovim has'
        self.assertIsNone(self.read())
        self.driver.settle()
        self.assertEqual(self.editor.text(), TEXT)
        self.assertEqual(self.read(), TEXT)

    def test_text_that_cannot_be_kept_is_taken_back(self):
        self.driver.type(':put =repeat(\'x\', 100001)<CR>')
        self.driver.settle()
        self.assertEqual(self.editor.text(), TEXT)
        self.assertIn('too long', self.driver.said[-1])
        self.assertEqual(self.read(), TEXT)
        self.driver.type('i<C-v>xff<Esc>')
        self.assertEqual(self.read(), self.editor.text())
        self.editor.text().encode()

    def test_a_neovim_that_cannot_start(self):
        with patch.object(neovim, 'ENGINE') as engine:
            engine.read_text.return_value = 'error("too old")'
            driver = self.start(TEXT, 'python')
            wait(lambda: driver.editor.vim_problem)
        self.assertFalse(driver.editor.vim)
        self.assertIn('0.11', driver.editor.vim_problem)
        self.assertEqual(driver.type('new '), 'new ' + TEXT)

    def test_waiting_for_the_rest_of_a_command_is_no_trouble(self):
        with patch.multiple(patience, NOTICE=30, DOUBT=30, GIVE_UP=60):
            for half in ('f', '"', 'd', 'g', '2', 'r', 'i<C-r>', 'i<C-v>', '<C-w>', 'q'):
                with self.subTest(half=half):
                    self.driver.press(half)
                    until = time.monotonic() + .25
                    wait(lambda: time.monotonic() > until)
                    self.assertEqual((self.session.restarts, self.session.patience.is_busy), ([], False))
                    self.assertEqual(self.read(), TEXT)
                    self.driver.type('<Esc>')


if __name__ == '__main__':
    unittest.main()
