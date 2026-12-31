"""Every key press has one name in Neovim, or belongs to the window."""
import unittest

from .testing import QtCase
from PySide6.QtCore import QEvent, Qt
from PySide6.QtGui import QKeyEvent

from .keys import name_key, spell

NONE, CONTROL, SHIFT = Qt.NoModifier, Qt.ControlModifier, Qt.ShiftModifier


class KeyTests(QtCase):
    def check(self, expected, key, held=NONE, text=''):
        self.assertEqual(name_key(QKeyEvent(QEvent.KeyPress, key, held, text)), expected, (key, held, text))

    def test_keys_for_vim(self):
        for expected, *pressed in (
            ('a', Qt.Key_A, NONE, 'a'), ('D', Qt.Key_D, SHIFT, 'D'), ('<lt>', Qt.Key_Less, NONE, '<'),
            ('é', Qt.Key(0), NONE, 'é'), (' ', Qt.Key_Space, NONE, ' '),
            ('<C-u>', Qt.Key_U, CONTROL, '\x15'), ('<C-w>', Qt.Key_W, CONTROL, '\x17'), ('<C-c>', Qt.Key_C, CONTROL),
            ('<C-[>', Qt.Key_BracketLeft, CONTROL, '\x1b'), ('<C-^>', Qt.Key_6, CONTROL),
            ('<Esc>', Qt.Key_Escape, NONE, '\x1b'), ('<CR>', Qt.Key_Enter, Qt.KeypadModifier, '\r'),
            ('<S-Tab>', Qt.Key_Backtab, SHIFT), ('<S-Down>', Qt.Key_Down, SHIFT), ('<C-Left>', Qt.Key_Left, CONTROL),
            ('<BS>', Qt.Key_Backspace, SHIFT, '\b'), ('<C-BS>', Qt.Key_Backspace, CONTROL),
            ("'", Qt.Key_Dead_Acute), ('^', Qt.Key_Dead_Circumflex), ('`', Qt.Key_Dead_Grave),
            ('@', Qt.Key_At, Qt.GroupSwitchModifier, '@'),
        ):
            self.check(expected, *pressed)

    def test_keys_for_the_window(self):
        for pressed in (
            (Qt.Key_S, CONTROL, '\x13'), (Qt.Key_Return, CONTROL, '\r'), (Qt.Key_Space, CONTROL),
            (Qt.Key_V, CONTROL | SHIFT, '\x16'), (Qt.Key_Tab, CONTROL), (Qt.Key_Equal, CONTROL), (Qt.Key_0, CONTROL),
            (Qt.Key_F6,), (Qt.Key_F8, SHIFT), (Qt.Key_Left, Qt.AltModifier), (Qt.Key_F, Qt.AltModifier, 'f'),
            (Qt.Key_Insert, SHIFT), (Qt.Key_Shift, SHIFT), (Qt.Key_Control, CONTROL), (Qt.Key_Dead_Cedilla,),
        ):
            self.check('', *pressed)

    def test_text_cannot_become_the_name_of_a_key(self):
        self.assertEqual(spell('<Esc>:q!<CR>'), '<lt>Esc>:q!<lt>CR>')


if __name__ == '__main__':
    unittest.main()
