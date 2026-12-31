"""Problems: found while someone types, kept at their place, and shown."""
import unittest
from unittest.mock import patch

from .testing import ServedCase, needs_pyright, EditorCase
from PySide6.QtCore import QEvent
from PySide6.QtWidgets import QApplication, QToolTip

from . import checking
from .drive import wait
from .editor import CodeEditor
from .processes import running

TEXT = 'fine\nis wrong é🪐 wrong\ncareless\n'


class ProblemCase(ServedCase):
    """The same with and without Vim keys."""

    def open(self, text=TEXT, **options):
        driver = self.start(text, **options)
        self.editor, self.surface = driver.editor, driver.surface
        wait(lambda: self.editor.checker.state == 'ready', what='checking')
        return driver

    def find_places(self):
        return [problem[:2] for problem in self.editor.problems]


class ProblemTests(ProblemCase):
    def test_they_are_shown(self):
        for vim in (True, False):
            with self.subTest(vim=vim):
                self.open(vim=vim)
                self.assertEqual(self.editor.problems, [
                    (1, 3, 'wrong\nas you see', True), (1, 13, 'wrong\nas you see', True),
                    (2, 0, 'careless\nas you see', False)])
                colors = self.editor.colors
                self.assertEqual(self.surface.gutter.problems, {1: colors.error, 2: colors.warning})
                self.assertEqual(self.editor.strip.problems.text(), '3 problems')
                self.assertEqual([mark.cursor.selectedText() for mark in self.surface.marks['problem']],
                                 ['wrong', 'wrong', 'careless'])

    def test_they_move_with_the_text_and_go_away_when_it_is_right(self):
        driver = self.open()
        heard = []
        self.editor.problems_changed.connect(lambda: heard.append(len(self.editor.problems)))
        driver.type('Onew<CR>lines<Esc>')
        self.assertEqual(self.find_places(), [(3, 3), (3, 13), (4, 0)])  # At once, before anyone checked again.
        self.assertEqual(set(self.surface.gutter.problems), {3, 4})
        driver.type(':%s/wrong/right/g<CR>')
        wait(lambda: self.find_places() == [(4, 0)])
        driver.type('Gdd')
        wait(lambda: not self.editor.problems)
        self.assertEqual((heard[-1], self.editor.strip.problems.isVisible()), (0, False))

    def test_going_from_one_to_the_next(self):
        for vim in (True, False):
            with self.subTest(vim=vim):
                driver = self.open(vim=vim)
                for keys, place in (('<F8>', (1, 3)), ('<F8>', (1, 13)), ('<F8>', (2, 0)), ('<F8>', (1, 3)),
                                    ('<S-F8>', (2, 0)), ('<S-F8>', (1, 13))):
                    driver.type(keys)
                    self.assertEqual(driver.place, place)
                self.assertIn('wrong', self.editor.strip.line.message)

    def test_vim_knows_them_too(self):
        driver = self.open()
        for keys, place in ((']d', (1, 3)), ('2]d', (2, 0)), ('[d', (1, 13))):
            driver.type(keys)
            self.assertEqual(driver.place, place)

    def test_one_under_the_pointer_is_explained(self):
        self.open()
        self.surface.hovered.emit((1, 5), self.surface.mapToGlobal(self.surface.rect().center()))
        self.assertIn('wrong', QToolTip.text())
        self.surface.hovered.emit((0, 0), self.surface.mapToGlobal(self.surface.rect().center()))
        wait(lambda: not QToolTip.isVisible())

    def test_a_place_without_letters_is_marked_on_the_next_one(self):
        self.open('ab\n')
        problem = {'range': {'start': {'line': 0, 'character': 1}, 'end': {'line': 0, 'character': 1}}, 'message': 'm'}
        self.editor.checker._see_problems(self.editor.checker.address, self.editor.checker.version, [problem])
        self.assertEqual(self.surface.marks['problem'][0].cursor.selectedText(), 'b')

    def test_a_long_text_is_left_alone(self):
        with patch.object(checking, 'LARGEST_TEXT', 30):
            driver = self.open('wrong\n')
            driver.type('30ix<Esc>')
            wait(lambda: self.editor.checker.state == 'large')
            driver.settle()
            self.assertEqual(self.editor.problems, [])
            self.assertIn('too long', self.editor.strip.line.message)
            driver.type('u')
            wait(lambda: self.editor.problems)
            self.editor.open('x' * 31, 'python')
            self.assertEqual((self.editor.checker.state, self.server.texts), ('large', {}))

    def test_the_language_server_is_told_when_an_editor_goes_away(self):
        first, second = self.open(), CodeEditor(self.services)
        second.open(TEXT, 'python')
        self.assertEqual(len(self.server.texts), 2)
        first.editor.open('', 'text')
        self.assertEqual(len(self.server.texts), 1)
        self.assertFalse(self.server.idle.isActive())
        second.deleteLater()  # Without a word, as when the window around it is closed.
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)
        self.assertEqual(self.server.texts, {})
        self.assertTrue(self.server.idle.isActive())

    def test_problems_come_back_after_an_accident(self):
        self.server.pause.setInterval(400)
        driver = self.open('wrong\n')
        driver.type('ocrash<Esc>')
        wait(lambda: self.server.failures)
        driver.type('dd')
        wait(lambda: self.server.state == 'ready' and self.editor.checker.state == 'ready')
        self.assertEqual((self.find_places(), len(self.server.failures)), ([(0, 0)], 1))
        self.assertEqual(driver.type('0x'), 'rong\n')


class WithoutServerTests(EditorCase):
    def test_nothing_is_missing_but_the_problems(self):
        driver = self.start('wrong\n')
        self.assertIn('Pyright', driver.editor.strip.line.message)
        self.assertEqual(driver.type('<F8><C-Space>x'), 'rong\n' if driver.editor.vim else 'xwrong\n')
        self.assertEqual(driver.editor.problems, [])
        self.assertFalse([program for program in running if 'stand_in' in ' '.join(program.arguments())])


@needs_pyright
class PyrightTests(ProblemCase):
    def setUp(self):
        with patch.object(ServedCase, 'setUp', EditorCase.setUp):
            super().setUp()
        self.services.language_server.state = 'stopped'

    def test_real_problems(self):
        driver = self.open('def f(a: int) -> int:\n    return b\n\nf("x")\n')
        self.assertEqual(self.find_places(), [(1, 11), (3, 2)])
        driver.type('jfbra')
        wait(lambda: self.find_places() == [(3, 2)])


if __name__ == '__main__':
    unittest.main()
