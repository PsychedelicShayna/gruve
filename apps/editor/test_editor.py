"""The editor as a window uses it. Everything here holds with and without Vim keys, unless it says so."""
import os
import subprocess
import sys
import unittest
from unittest.mock import patch

from .testing import EditorCase, VimCase
from PySide6.QtCore import QEvent, QPoint, QPointF, Qt
from PySide6.QtGui import QContextMenuEvent, QShortcut, QWheelEvent
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QDialog, QVBoxLayout, QWidget

from . import strip
from .drive import wait
from .editor import FONT_SIZE, LARGEST, SMALLEST, CodeEditor
from .languages import LANGUAGES
from .processes import running
from .services import EditorServices

TEXT = 'one two\nthree four\n'


class BothCase(EditorCase):
    def in_both(self, check, text=TEXT, language='text', **options):
        for vim in (True, False):
            if vim and self.services.vim_problem:
                continue
            with self.subTest(vim=vim):
                check(self.start(text, language, vim=vim, **options))

    def start(self, *arguments, **options):
        """Where typed letters go into the text, as they always do without Vim keys."""
        driver = super().start(*arguments, **options)
        if driver.editor.vim:
            driver.type('i')
        return driver


class WindowTests(BothCase):
    def read(self, driver):
        answers = []
        driver.editor.read(answers.append)
        wait(lambda: answers)
        return answers[0]

    def test_what_the_window_hears(self):
        def check(driver):
            heard, editor = [], driver.editor
            editor.changed.connect(lambda: heard.append('changed'))
            editor.modified_changed.connect(lambda modified: heard.append(modified))
            editor.cursor_moved.connect(lambda *place: heard.append(place))
            driver.type('')
            self.assertEqual((heard, editor.modified), ([], False))
            editor.insert('new ')
            driver.settle()
            self.assertEqual(heard[:2], [True, 'changed'])
            self.assertEqual((heard[-1], editor.modified), (driver.place, True))
            heard.clear()
            editor.undo()
            driver.settle()
            self.assertEqual((heard[:2], editor.modified, editor.text()), ([False, 'changed'], False, TEXT))
            heard.clear()
            editor.go_to(1, 3)
            driver.settle()
            self.assertEqual(heard, [(1, 3)])
            editor.open('other', 'text')
            driver.settle()
            self.assertEqual((heard[1:], editor.modified), ([(0, 0)], False))

        self.in_both(check)

    def test_a_text_comes_back_with_its_own_line_endings(self):
        def check(driver):
            for text in ('a\r\nb', 'a\nb\r\n', '', '\n\n', '\r\n', 'a\u2028b\n', '\ufeffa\n'):
                driver.editor.open(text, 'text')
                driver.settle()
                self.assertEqual(self.read(driver), text)
                driver.editor.insert('new\n')
                driver.settle()
                self.assertFalse(self.read(driver) == text)
                driver.editor.undo()
                driver.settle()
                self.assertEqual((self.read(driver), driver.editor.modified), (text, False))

        self.in_both(check)

    def test_saving_while_someone_types_on(self):
        def check(driver):
            driver.editor.insert('a')
            driver.type('<Esc>')
            saved = self.read(driver)
            driver.editor.insert('b')
            driver.settle()
            driver.editor.mark_saved(saved)
            self.assertTrue(driver.editor.modified)
            driver.editor.undo()
            driver.settle()
            self.assertFalse(driver.editor.modified)
            driver.editor.mark_saved()
            driver.editor.undo()
            driver.settle()
            self.assertTrue(driver.editor.modified)

        self.in_both(check)

    def test_what_is_no_text_is_refused_and_the_old_one_stays(self):
        def check(driver):
            for text in ('a\0b', '\ud800', 'x' * 100_001):
                with self.assertRaises(ValueError):
                    driver.editor.open(text)
            self.assertEqual(self.read(driver), TEXT)
            driver.editor.insert('a')
            driver.settle()
            self.assertEqual(self.read(driver), 'a' + TEXT)

        self.in_both(check)

    def test_inserting_is_one_step(self):
        def check(driver):
            answers = []
            driver.editor.insert('if a:\r\n\tb\0 <Esc>\n', answers.append)
            driver.settle()
            self.assertEqual((answers, driver.editor.text()), ([True], 'if a:\n\tb <Esc>\n' + TEXT))
            driver.editor.undo()
            driver.settle()
            self.assertEqual(driver.editor.text(), TEXT)
            driver.editor.redo()
            driver.settle()
            self.assertEqual(driver.editor.text(), 'if a:\n\tb <Esc>\n' + TEXT)

        self.in_both(check)

    def test_another_version_of_the_text_is_one_step(self):
        def check(driver):
            driver.editor.open('a\r\nb\r\n', 'text')
            driver.editor.replace_all('c\nb\nd\n')
            driver.settle()
            self.assertEqual(self.read(driver), 'c\r\nb\r\nd\r\n')
            driver.editor.undo()
            driver.settle()
            self.assertEqual(self.read(driver), 'a\r\nb\r\n')

        self.in_both(check)

    def test_going_somewhere(self):
        def check(driver):
            for place, expected in (((1, 2), (1, 2)), ((0,), (0, 0)), ((99, 99), (1, 10))):
                driver.editor.go_to(*place)
                driver.settle()
                self.assertEqual(driver.place, expected)

        self.in_both(check)
        self.in_both(lambda driver: (driver.editor.go_to(180), driver.settle(), self.assertGreater(driver.top, 100)),
                     text=TEXT * 100)

    def test_a_locked_text(self):
        def check(driver):
            driver.editor.set_read_only(True)
            answers = []
            driver.editor.insert('x', answers.append)
            driver.type('<Esc>x<Tab><CR><BS>p<C-S-v>')
            self.assertEqual((answers, driver.editor.text(), driver.editor.is_typing), ([False], TEXT, False))
            driver.type('<Esc><Down>')
            driver.editor.open(TEXT, 'text', read_only=True)
            driver.type('x<Del>')
            self.assertEqual(driver.editor.text(), TEXT)
            driver.editor.set_read_only(False)
            driver.type('x')
            self.assertNotEqual(driver.editor.text(), TEXT)

        self.in_both(check)

    def test_the_size_of_letters(self):
        def check(driver):
            sizes = []
            driver.editor.font_size_changed.connect(sizes.append)
            driver.type('<C-=><C-+><C--><C-0>')
            self.assertEqual(sizes, [FONT_SIZE + 1, FONT_SIZE + 2, FONT_SIZE + 1, FONT_SIZE])
            for up in (True, False):
                turn = QPoint(0, 120 if up else -120)
                QApplication.sendEvent(driver.surface.viewport(), QWheelEvent(
                    QPointF(9, 9), QPointF(9, 9), turn, turn, Qt.NoButton, Qt.ControlModifier, Qt.NoScrollPhase, False))
            self.assertEqual(sizes[4:], [FONT_SIZE + 1, FONT_SIZE])
            for wanted, expected in ((1, SMALLEST), (999, LARGEST)):
                driver.editor.set_font_size(wanted)
                self.assertEqual(driver.surface.font().pixelSize(), expected)
            self.assertEqual(driver.type(''), TEXT)

        self.in_both(check)

    def test_the_menu(self):
        def open_menu(driver):
            point = QPoint(5, 5)
            QApplication.sendEvent(driver.surface.viewport(), QContextMenuEvent(
                QContextMenuEvent.Mouse, point, driver.surface.viewport().mapToGlobal(point)))
            menu = QApplication.activePopupWidget()
            actions = {action.text().partition('\t')[0]: action for action in menu.actions() if action.text()}
            return menu, actions

        def choose(driver, name):
            menu, actions = open_menu(driver)
            self.assertTrue(actions[name].isEnabled(), name)
            actions[name].trigger()
            menu.close()
            driver.settle()
            return driver.editor.text()

        def check(driver):
            QApplication.clipboard().setText('new ')
            menu, actions = open_menu(driver)
            self.assertEqual({name for name, action in actions.items() if action.isEnabled()},
                             {'Paste', 'Undo', 'Redo', 'Select all'})
            menu.close()
            self.assertEqual(choose(driver, 'Paste'), 'new ' + TEXT)
            self.assertEqual(choose(driver, 'Undo'), TEXT)
            self.assertEqual(choose(driver, 'Redo'), 'new ' + TEXT)
            choose(driver, 'Select all')
            choose(driver, 'Copy')
            self.assertEqual(QApplication.clipboard().text().rstrip('\n'), 'new ' + TEXT.rstrip('\n'))
            self.assertEqual(choose(driver, 'Cut'), '')

        self.in_both(check)

    def test_keys_that_belong_to_the_window(self):
        def check(driver):
            heard = []
            for keys in ('Ctrl+S', 'Ctrl+Return', 'Ctrl+W', 'Ctrl+Tab'):
                QShortcut(keys, driver.editor, lambda keys=keys: heard.append(keys))
            driver.editor.activateWindow()
            wait(lambda: driver.editor.isActiveWindow())
            for key in (Qt.Key_S, Qt.Key_Return, Qt.Key_W, Qt.Key_Tab):
                QTest.keyClick(driver.surface, key, Qt.ControlModifier)
            driver.type('<Esc>')
            # Ctrl+W deletes a word or starts a command in Vim, so there it cannot close anything.
            self.assertEqual(heard, ['Ctrl+S', 'Ctrl+Return', *['Ctrl+W'] * (not driver.editor.vim), 'Ctrl+Tab'])

        self.in_both(check)

    def test_escape_does_not_close_the_window_around_it(self):
        def check(driver):
            dialog = QDialog()
            self.addCleanup(dialog.deleteLater)
            QVBoxLayout(dialog).addWidget(driver.editor)
            dialog.show()
            driver.surface.setFocus()
            for _ in range(3):
                QTest.keyClick(driver.surface, Qt.Key_Escape)
                driver.settle()
            self.assertTrue(dialog.isVisible())
            driver.editor.setParent(None)

        self.in_both(check)

    def test_every_language_can_be_opened(self):
        def check(driver):
            for name, language in LANGUAGES.items():
                driver.editor.open('# a\nlocal b = "c"\n', name)
                driver.settle()
                self.assertEqual(driver.surface.view.wraps, language.wrap)
                self.assertIn(driver.type('')[0], '#')
            driver.editor.open(TEXT, 'text', wrap=False)
            self.assertFalse(driver.surface.view.wraps)

        self.in_both(check)

    def test_an_editor_that_goes_away_leaves_nothing_behind(self):
        def check(driver):
            self.services.soon.stop()  # Or the next Neovim is made ready.
            self.assertLessEqual(len(running), 1)
            driver.editor.dispose()
            driver.editor.dispose()
            wait(lambda: not running)

        self.in_both(check)


class PlainTests(EditorCase):
    """Without Vim keys, the editor does what other editors do."""

    def open(self, text='', language='python'):
        driver = self.start(text, language, vim=False)
        self.editor = driver.editor
        return driver

    def test_it_says_why_there_are_no_vim_keys(self):
        self.services.vim_problem = 'Vim keys need Neovim.'
        driver = self.start(TEXT, 'text')
        self.assertEqual((driver.editor.vim, driver.editor.vim_mode, driver.editor.is_typing), (False, '', True))
        self.assertEqual(driver.editor.strip.line.message, 'Vim keys need Neovim.')
        self.assertFalse(driver.editor.set_vim(True))
        self.assertEqual(driver.type('x'), 'x' + TEXT)
        self.assertEqual(running, set())

    def test_indentation(self):
        driver = self.open()
        self.assertEqual(driver.type('if a:<CR>b(<CR>c'), 'if a:\n    b(\n        c\n')
        self.assertEqual(driver.type('<CR><BS>)<CR><BS>d'), 'if a:\n    b(\n        c\n    )\nd\n')
        self.assertEqual(driver.type('<Home><Tab>'), 'if a:\n    b(\n        c\n    )\n    d\n')
        self.assertEqual(driver.type('<S-Tab><End>e<BS><BS><BS>'), 'if a:\n    b(\n        c\n    )\n')
        driver = self.open('a\n\n  b\nc\n')
        for _ in range(3):
            driver.type('<S-Down>')
        self.assertEqual(driver.type('<Tab>'), '    a\n\n      b\nc\n')
        self.assertEqual(driver.type('<S-Tab><S-Tab>'), 'a\n\nb\nc\n')
        self.assertEqual(driver.type('<C-z>'), 'a\n\n  b\nc\n')
        self.assertEqual(driver.type('<C-z>'), '    a\n\n      b\nc\n')

    def test_prose_is_not_indented_deeper_after_a_colon(self):
        driver = self.open('', 'text')
        self.assertEqual(driver.type('as follows:<CR>  a<CR>b'), 'as follows:\n  a\n  b\n')

    def test_the_find_bar(self):
        driver = self.open('one Two\ntwo é🪐 two\n', 'text')
        find, surface = self.editor.find, self.editor.surface
        driver.type('<C-f>')
        self.assertTrue(find.isVisible() and find.field.hasFocus())
        QTest.keyClicks(find.field, 'two')
        self.assertEqual((find.count.text(), len(surface.matches)), ('3 found', 2))
        for key, held, place, count in (
            (Qt.Key_Return, Qt.NoModifier, (0, 7), '1 of 3'), (Qt.Key_Return, Qt.NoModifier, (1, 3), '2 of 3'),
            (Qt.Key_Return, Qt.NoModifier, (1, 11), '3 of 3'), (Qt.Key_Return, Qt.NoModifier, (0, 7), '1 of 3'),
            (Qt.Key_Return, Qt.ShiftModifier, (1, 11), '3 of 3'),
        ):
            QTest.keyClick(find.field, key, held)
            self.assertEqual((driver.place, find.count.text()), (place, count))
            self.assertEqual(surface.textCursor().selectedText().lower(), 'two')
        QTest.keyClicks(find.field, 'x')
        self.assertEqual((find.count.text(), surface.matches), ('0 found', {}))
        find.field.setText('Two')
        self.assertEqual(find.count.text(), '1 found')
        QTest.keyClick(find.field, Qt.Key_Escape)
        self.assertFalse(find.isVisible() or surface.matches)
        self.assertTrue(surface.hasFocus())

    def test_finding_goes_on_while_the_text_changes(self):
        driver = self.open('two two\n', 'text')
        find = self.editor.find
        driver.type('<C-f>')
        find.field.setText('two')
        driver.surface.setFocus()
        self.assertEqual(driver.type('two '), 'two two two\n')
        self.assertEqual(find.count.text(), '3 found')
        driver.type('<F3>')
        self.assertEqual(driver.place, (0, 7))
        driver.type('<S-F3>')
        self.assertEqual(driver.place, (0, 3))
        driver.type('<Esc>')
        self.assertFalse(find.isVisible())

    def test_copying_keeps_characters_that_qt_would_change(self):
        for copy in ('<C-S-c>', '<C-c>', '<C-Insert>'):
            driver = self.open('a\u2028b\u00a0c\n', 'text')
            driver.type('<S-End>' + copy)
            data = QApplication.clipboard().mimeData()
            self.assertEqual((data.formats(), data.text()), (['text/plain'], 'a\u2028b\u00a0c'))
            self.assertEqual(driver.type('<End><C-S-v>'), 'a\u2028b\u00a0ca\u2028b\u00a0c\n')

    def test_quitting_after_a_copy(self):
        """The clipboard still holds the text when Python is gone already. Qt crashed on what Python had made."""
        code = ('from PySide6.QtWidgets import QApplication\n'
                'app = QApplication([])\n'
                f'from {__package__}.colors import Palette\nfrom {__package__}.surface import Surface\n'
                'surface = Surface(Palette())\n'
                'surface.load("one")\n'
                'surface.selectAll()\n'
                'surface.copy()\n')
        ended = subprocess.run([sys.executable, '-c', code], capture_output=True, text=True, timeout=30,
                               env=os.environ | {'QT_QPA_PLATFORM': 'offscreen'})
        self.assertEqual((ended.returncode, ended.stderr), (0, ''))

    def test_a_paste_is_one_step(self):
        QApplication.clipboard().setText('b\r\n\0c')
        driver = self.open('a\n', 'text')
        self.assertEqual(driver.type('<C-v>'), 'b\nca\n')
        self.assertEqual(driver.type('<C-z>'), 'a\n')


class SwitchTests(VimCase):
    def test_vim_keys_can_be_turned_off_and_on(self):
        driver = self.start(TEXT, 'text')
        editor, modes = driver.editor, []
        editor.mode_changed.connect(modes.append)
        for half in ('', 'i', 'v', 'd', '2', ':s', '/t', 'R', 'qa'):
            with self.subTest(half=half):
                driver.press(half)
                self.assertTrue(editor.set_vim(False))
                driver.settle()
                self.assertEqual((editor.vim, editor.vim_mode, modes[-1]), (False, '', ''))
                self.assertFalse(editor.strip.line.typing)
                text = driver.type('new ')
                self.assertIn('new ', text)
                self.assertEqual(self.read(driver), text)
                self.assertTrue(editor.set_vim(True))
                driver.settle()
                self.assertEqual((editor.vim_mode, modes[-1]), ('NORMAL', 'NORMAL'))
                self.assertEqual(driver.type('u'), TEXT)  # What was typed without them can be undone with them.
        self.assertEqual(driver.type('dd'), 'three four\n')

    def read(self, driver):
        answers = []
        driver.editor.read(answers.append)
        wait(lambda: answers)
        return answers[0]

    def test_whether_words_would_go_into_the_text(self):
        """For a program that types what someone says, and must not type commands."""
        driver = self.start(TEXT, 'text')
        for keys, expected in (('', False), ('i', True), ('<Esc>', False), ('R', True), ('<Esc>', False), ('v', False),
                               ('<Esc>', False), ('/', False), ('<Esc>', False), ('d', False), ('<Esc>', False)):
            driver.press(keys)
            wait(lambda: driver.editor.is_typing == expected)
        driver.type('')
        driver.editor.set_vim(False)
        driver.settle()
        self.assertTrue(driver.editor.is_typing)

    def test_a_screen_reader_hears_what_is_only_seen(self):
        with patch.object(strip, 'QAccessible') as accessible:
            accessible.isActive.return_value = True
            driver = self.start(TEXT, 'text')
            for keys in ('i', '<Esc>', '/nowhere', '<CR>'):
                driver.type(keys)
            said = [call.args[0].message() for call in accessible.updateAccessibility.call_args_list]
        self.assertEqual(said[:5], ['Normal', 'Insert', 'Normal', 'Command', 'Normal'])
        self.assertIn('E486', said[-1])


class ServicesTests(VimCase):
    def test_a_neovim_is_ready_in_advance(self):
        self.services.soon.setInterval(1)
        self.services.prepare()
        spare = self.services.spare
        self.services.prepare()
        wait(lambda: spare.is_ready)
        self.assertEqual(len(running), 1)
        driver = self.start(TEXT, 'text')
        self.assertIs(driver.session.neovim, spare)
        wait(lambda: self.services.spare and self.services.spare.is_ready)
        self.assertEqual(len(running), 2)
        self.assertEqual((driver.type('dd'), spare.complaints), ('three four\n', []))

    def test_one_that_nobody_uses_ends(self):
        self.services.unused.setInterval(1)
        self.services.prepare()
        wait(lambda: not self.services.spare)
        wait(lambda: not running)

    def test_one_that_dies_is_not_given_to_anyone(self):
        self.services.prepare()
        wait(lambda: self.services.spare.is_ready)
        self.services.spare.program.kill()
        wait(lambda: not self.services.spare)
        self.assertEqual(self.start(TEXT, 'text').type('dd'), 'three four\n')

    def test_each_editor_has_its_own_undo_and_registers(self):
        first, second = self.start('a\n', 'text'), self.start('b\n', 'text')
        first.type('yyp')
        self.assertEqual(second.type('p'), 'b\n')
        self.assertEqual(second.type('x'), '')
        self.assertEqual((first.type('u'), second.type('u')), ('a\n', 'b\n'))

    def test_going_away_without_a_word_ends_everything(self):
        window = QWidget()
        services = EditorServices(parent=window)
        services.language_server.state = 'missing'
        editor = CodeEditor(services, parent=window)
        editor.open(TEXT, 'text')
        services.prepare()
        self.assertEqual(len(running), 2)
        window.deleteLater()
        QApplication.sendPostedEvents(None, QEvent.DeferredDelete)
        wait(lambda: not running)

    def test_after_the_end_nothing_starts_again(self):
        self.services.dispose()
        self.services.prepare()
        self.assertIsNone(self.services.spare)
        self.assertFalse(self.services.soon.isActive())


class PackageTests(unittest.TestCase):
    def test_qt_is_only_loaded_when_it_is_needed(self):
        """So that a computer without it can skip these tests, and still use what is not about windows."""
        names = 'CodeEditor, EditorServices, LANGUAGES, Language, Palette'
        for options, code in (
            (['-S'], f'from {__package__} import LANGUAGES, Language'),
            ([], f'from {__package__} import {names}; assert "PySide6" in sys.modules'),
            ([], f'from {__package__} import *; [{names}]'),
        ):
            code = f'import sys, {__package__}; assert "PySide6" not in sys.modules; {code}'
            ended = subprocess.run([sys.executable, *options, '-c', code], capture_output=True, text=True, timeout=60)
            self.assertEqual(ended.stderr, '')
        with self.assertRaises(AttributeError):
            sys.modules[__package__].something_else


if __name__ == '__main__':
    unittest.main()
