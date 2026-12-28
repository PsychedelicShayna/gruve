"""Input methods, the clipboard, the mouse and accessibility, which all bypass ordinary keys."""
import unittest

from .testing import VimCase
from PySide6.QtCore import QEvent, QMimeData, QPointF, Qt
from PySide6.QtGui import QInputMethodQueryEvent, QMouseEvent, QTextCursor
from PySide6.QtWidgets import QApplication

from .drive import wait

TEXT = 'one two\nthree four\n'


class InputMethodTests(VimCase):
    def setUp(self):
        super().setUp()
        self.driver = self.start(TEXT, 'text')
        self.surface = self.driver.surface

    def find_unfinished(self):
        return self.surface.find_caret_block().layout().preeditAreaText()

    def is_composing(self):
        return self.surface.testAttribute(Qt.WA_InputMethodEnabled)

    def test_it_is_only_there_while_text_is_typed(self):
        for keys, expected in (
            ('', False), ('i', True), ('<Esc>', False), ('v', False), ('<Esc>', False), ('R', True), ('<Esc>', False),
            ('/', True), ('<Esc>', False), (':', True), ('<Esc>', False),
        ):
            self.driver.type(keys)
            self.assertEqual(self.is_composing(), expected, keys)
        self.driver.press('d')  # Half a command.
        self.assertFalse(self.is_composing())
        self.driver.type('d')

    def test_a_composed_word_is_part_of_what_was_typed(self):
        """So one u takes all of it back, and . repeats all of it."""
        self.driver.type('ia')
        self.driver.compose('にほ')
        self.assertEqual(self.find_unfinished(), 'にほ')
        self.assertEqual(self.driver.editor.text(), 'a' + TEXT)  # Unfinished words are only shown.
        self.driver.compose('', '日本')
        self.driver.settle()
        self.assertEqual(self.find_unfinished(), '')
        self.assertEqual(self.driver.type('b<Esc>'), 'a日本b' + TEXT)
        self.assertEqual(self.driver.type('$.'), 'a日本bone twa日本bo\nthree four\n')
        self.assertEqual(self.driver.type('uu'), TEXT)
        self.driver.type('Rx')
        self.driver.compose('', 'é')
        self.driver.settle()
        self.assertEqual(self.driver.type('<Esc>'), 'xée two\nthree four\n')

    def test_words_that_look_like_keys(self):
        self.driver.type('i')
        self.driver.compose('', '<Esc>dd')
        self.driver.settle()
        self.assertEqual(self.driver.type('<Esc>'), '<Esc>dd' + TEXT)

    def test_a_word_in_the_command_line(self):
        line = self.driver.editor.strip.line
        self.driver.type('/thr')
        self.driver.compose('ee')
        self.assertEqual((line.preedit, self.find_unfinished()), ('ee', ''))
        event = QInputMethodQueryEvent(Qt.ImCursorRectangle)
        QApplication.sendEvent(self.surface, event)
        self.assertGreater(self.surface.mapTo(self.driver.editor, event.value(Qt.ImCursorRectangle).topLeft()).y(),
                           self.driver.editor.strip.y())  # Its window opens at the command line.
        self.driver.compose('', 'ee')
        self.driver.settle()
        self.assertEqual((line.before, line.preedit), ('/three', ''))
        self.driver.type('<CR>')
        self.assertEqual(self.driver.place, (1, 0))

    def test_an_unfinished_word_goes_away_with_the_mode(self):
        self.driver.type('i')
        self.driver.compose('にほ')
        self.driver.compose('')
        self.driver.type('<Esc>')
        self.assertEqual((self.find_unfinished(), self.driver.editor.text()), ('', TEXT))

    def test_a_correction_of_words_already_there(self):
        """As some input methods and dictation do: take back so many letters and write others."""
        self.driver.type('A six')
        self.surface.hands.compose('seven', -3, 3)
        self.driver.settle()
        self.assertEqual(self.driver.type('<Esc>'), 'one two seven\nthree four\n')


class ClipboardTests(VimCase):
    def setUp(self):
        super().setUp()
        self.driver = self.start(TEXT, 'text')
        self.clipboard = QApplication.clipboard()
        self.clipboard.setText('from elsewhere')
        self.changes = []
        self.clipboard.dataChanged.connect(self.note_change)
        self.addCleanup(self.clipboard.dataChanged.disconnect, self.note_change)

    def note_change(self):
        self.changes.append(self.clipboard.text())

    def test_yanking_and_deleting_stay_in_the_editor(self):
        self.driver.type('yyddpxviwyVjdu"ayy"bp:reg<CR>:%y<CR>ciwx<Esc>')
        self.assertEqual((self.changes, self.clipboard.text()), ([], 'from elsewhere'))

    def test_the_plus_register_is_the_clipboard(self):
        self.driver.type('"+yiw')
        self.assertEqual(self.changes, ['one'])
        self.driver.type('"+yy')
        self.assertEqual(self.changes[1:], ['one two\n'])
        self.clipboard.setText('a\r\nb')
        self.assertEqual(self.driver.type('$"+p'), 'one twoa\nb\nthree four\n')
        self.clipboard.setText('line\n')
        self.assertEqual(self.driver.type('gg"+P').split('\n')[0], 'line')
        self.assertIn('line', self.driver.type('A<C-r>+<Esc>'))

    def test_the_star_register_is_the_selection_of_the_desktop(self):
        copied = []
        self.driver.session.copied.connect(lambda register, text: copied.append((register, text)))
        self.driver.type('"*yiw')
        self.assertEqual((copied, self.changes), ([('*', 'one')], []))

    def test_pasting_is_one_step_and_works_in_every_mode(self):
        pasted = 'if a:\n\tb < c <Esc>\n    d'
        self.clipboard.setText(pasted)
        for mode in ('', 'i', 'v', 'V', 'd', '3', '"', 'R'):
            with self.subTest(mode=mode):
                self.driver.press(mode + '<C-S-v>')
                self.driver.settle()
                self.driver.type('<Esc>')
                self.assertIn(pasted, self.driver.editor.text())
                self.assertEqual(self.driver.type('u'), TEXT)

    def test_only_one_line_fits_in_the_command_line(self):
        self.clipboard.setText('two\nthree')
        self.driver.type('/<C-S-v>')
        self.assertEqual(self.driver.editor.strip.line.before, '/two')
        self.assertEqual(self.driver.type('<CR>x'), 'one wo\nthree four\n')

    def test_a_drop_or_paste_from_qt_goes_the_same_way(self):
        data = QMimeData()
        data.setText('dropped\0 ')
        self.driver.type('i')
        self.surface = self.driver.surface
        self.surface.insertFromMimeData(data)
        self.driver.settle()
        self.assertEqual(self.driver.type('<Esc>'), 'dropped ' + TEXT)

    def test_copying_what_is_selected(self):
        for keys, expected in (
            ('viw<C-S-c>', 'one'), ('<Esc>V<C-S-c>', 'one two\n'), ('<Esc>gg0<C-v>jl<C-S-c>', 'on\nth'),
        ):
            self.driver.type(keys)
            self.assertEqual(self.changes[-1], expected)
        self.changes.clear()
        self.driver.type('<Esc><C-S-c>')
        self.assertEqual(self.changes, [])

    def test_a_locked_text_does_not_take_any(self):
        answers = []
        self.driver.editor.set_read_only(True)
        self.driver.editor.insert('x', answers.append)
        self.driver.type('<C-S-v>ddix<Esc>"+p')
        self.assertEqual((answers, self.driver.editor.text()), ([False], TEXT))
        self.driver.editor.set_read_only(False)
        self.assertNotEqual(self.driver.type('dd'), TEXT)


class MouseTests(VimCase):
    def setUp(self):
        super().setUp()
        self.driver = self.start(TEXT * 3, 'text')
        self.surface = self.driver.surface

    def find_point(self, row, column):
        """The middle of a letter."""
        block = self.surface.document().findBlockByNumber(row)
        area = self.surface.blockBoundingGeometry(block).translated(self.surface.contentOffset())
        line = block.layout().lineForTextPosition(column)
        middle = (line.cursorToX(column)[0] + line.cursorToX(column + 1)[0]) / 2
        return QPointF(area.left() + middle, area.top() + line.y() + line.height() / 2)

    def send(self, kind, row, column, button=Qt.LeftButton, buttons=Qt.LeftButton, held=Qt.NoModifier):
        point = self.find_point(row, column)
        QApplication.sendEvent(self.surface.viewport(), QMouseEvent(kind, point, point, button, buttons, held))

    def click(self, *place, **options):
        self.send(QEvent.MouseButtonPress, *place, **options)
        self.send(QEvent.MouseButtonRelease, *place, **options)

    def forget_clicks(self):
        self.surface.last_click.invalidate()

    def test_clicking_and_dragging(self):
        self.click(1, 4)
        self.driver.settle()
        self.assertEqual((self.driver.place, self.driver.editor.vim_mode), ((1, 4), 'NORMAL'))
        self.forget_clicks()
        self.send(QEvent.MouseButtonPress, 0, 4)
        for column in (1, 3, 4):
            self.send(QEvent.MouseMove, 1, column, button=Qt.NoButton)
        self.send(QEvent.MouseButtonRelease, 1, 4)
        self.driver.settle()
        self.assertEqual(self.surface.find_selected_text(), 'two\nthree')
        self.assertEqual(self.driver.type('d').split('\n')[0], 'one  four')

    def test_clicking_twice_and_three_times(self):
        for clicks, expected in ((2, 'three'), (3, 'three four\n')):
            self.forget_clicks()
            for _ in range(clicks):
                self.click(1, 2)
            self.driver.settle()
            self.assertEqual(self.surface.find_selected_text(), expected)

    def test_clicking_while_typing_goes_on_typing_there(self):
        self.driver.type('ia')
        self.click(1, 0)
        self.driver.settle()
        self.assertEqual(self.driver.editor.vim_mode, 'INSERT')
        first, second = self.driver.type('b<Esc>').split('\n')[:2]
        self.assertEqual(first, 'aone two')
        self.assertIn(second, ('bthree four', 'tbhree four'))
        self.assertEqual(self.driver.type('u').split('\n')[:2], ['aone two', 'three four'])  # Each place by itself.

    def test_shift_and_click_selects(self):
        self.click(0, 0)
        self.forget_clicks()
        self.click(0, 2, held=Qt.ShiftModifier)
        self.driver.settle()
        self.assertEqual(self.surface.find_selected_text(), 'one')


class AccessibilityTests(VimCase):
    def test_only_what_changed_is_announced(self):
        """Qt turns each change of its document into one event for screen readers, with its exact extent."""
        driver, heard = self.start(TEXT * 200, 'markdown'), []
        driver.surface.document().contentsChange.connect(lambda *change: heard.append(change))
        for keys, expected in (
            ('x', [(0, 1, 0)]), ('u', [(0, 0, 1)]), ('jdd', [(7, 11, 0)]), ('u', [(7, 0, 11)]), ('gg', []),
            ('3w', []), ('/four<CR>', []),
            ('gg0ab', [(1, 0, 1)]), ('<Esc>', []), ('u', [(1, 1, 0)]), ('p', None), ('<C-d>', []), ('G', []),
            ('viwU', None),
        ):
            heard.clear()
            driver.type(keys)
            if expected is None:
                self.assertLess(sum(removed + added for _, removed, added in heard), 40, keys)
            else:
                self.assertEqual(heard, expected, keys)

    def test_the_place_of_the_cursor_is_that_of_qt(self):
        driver = self.start(TEXT, 'text')
        driver.type('jw')
        self.assertEqual(driver.surface.textCursor().position(), 14)
        driver.type('iab')
        self.assertEqual(driver.surface.textCursor().position(), 16)

    def test_a_program_that_writes_through_accessibility(self):
        """Such as dictation. Neovim follows, and can undo it."""
        driver = self.start(TEXT, 'text')
        cursor = QTextCursor(driver.surface.document())
        cursor.setPosition(3)
        cursor.insertText(' more')
        self.assertEqual(driver.type(''), 'one more two\nthree four\n')
        answers = []
        driver.editor.read(answers.append)
        wait(lambda: answers)
        self.assertEqual(answers, ['one more two\nthree four\n'])
        self.assertEqual(driver.type('u'), TEXT)

    def test_both_sides_change_it_at_once(self):
        driver = self.start(TEXT, 'text')
        driver.press('dd')
        QTextCursor(driver.surface.document()).insertText('new ')
        driver.settle()
        answers = []
        driver.editor.read(answers.append)
        wait(lambda: answers)
        if answers[0] is None:  # Refused once, so that nothing wrong is saved. Now they are equal.
            answers.clear()
            driver.settle()
            driver.editor.read(answers.append)
            wait(lambda: answers)
        self.assertEqual(answers[0], driver.editor.text())


if __name__ == '__main__':
    unittest.main()
