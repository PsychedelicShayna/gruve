import os
from pathlib import Path
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import Qt
    from PySide6.QtGui import QTextCursor
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("Qt is optional")

from .code_edit import PythonText
from .gallery import plain
from .syntax import LIMIT, by_line, parse, tokens


class SourceTests(unittest.TestCase):
    def test_utf8_and_multi_line_spans_reach_qt_in_utf16(self):
        source = 'x = """🪐\nmañana""" # 茶'
        fallback = by_line(source, tokens(source))
        self.assertEqual(fallback, {0: [(4, 5, "string")], 1: [(0, 9, "string"), (10, 3, "comment")]})
        self.assertEqual(parse(source)[1], fallback)
        self.assertEqual(parse("#" * (LIMIT + 1)), ("Large file", {}))

    def test_no_neovim_and_incomplete_python(self):
        with patch.object(Path, "exists", return_value=False):
            name, lines = parse("if True:\n    print(")
        self.assertEqual(name, "Python tokens")
        self.assertEqual(lines[0][0], (0, 2, "keyword"))


class MotionTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])

    def setUp(self):
        self.code = PythonText()
        self.addCleanup(self.code.deleteLater)
        self.code.setPlainText("alpha\nbeta\ngamma")
        self.code.set_vim(True)

    def keys(self, text):
        QTest.keyClicks(self.code, text)
        return plain(self.code)

    def test_delete_yank_paste_undo_redo(self):
        self.assertEqual(self.keys("jdd"), "alpha\ngamma")
        self.assertEqual(self.keys("P"), "alpha\nbeta\ngamma")
        self.assertEqual(self.keys("yyp"), "alpha\nbeta\nbeta\ngamma")
        self.assertEqual(self.keys("u"), "alpha\nbeta\ngamma")
        QTest.keyClick(self.code, Qt.Key_R, Qt.ControlModifier)
        self.assertEqual(plain(self.code), "alpha\nbeta\nbeta\ngamma")
        self.assertEqual(self.keys("Gdd"), "alpha\nbeta\nbeta")
        self.assertEqual(self.keys("ggdd"), "beta\nbeta")
        self.assertEqual(self.keys("dddd"), "")

    def test_insert_open_line_and_escape(self):
        self.assertEqual(self.keys("A!"), "alpha!\nbeta\ngamma")
        QTest.keyClick(self.code, Qt.Key_Escape)
        self.assertTrue(self.code.normal)
        self.assertEqual(self.keys("oif True:"), "alpha!\nif True:\nbeta\ngamma")
        QTest.keyClick(self.code, Qt.Key_Return)
        self.keys("pass")
        QTest.keyClick(self.code, Qt.Key_Escape)
        self.assertEqual(self.keys("O# ok"), "alpha!\nif True:\n    # ok\n    pass\nbeta\ngamma")
        self.code.set_vim(False)
        self.assertFalse(self.code.normal)
        self.code.moveCursor(QTextCursor.End)
        self.assertTrue(self.keys("dd").endswith("gammadd"))

    def test_word_movement_and_character_delete(self):
        self.code.setPlainText("one two three")
        self.assertEqual(self.keys("wwb0wx"), "one wo three")
        self.assertEqual(self.keys("$hx"), "one wo thre")

    def test_normal_tab_does_not_edit_and_shift_enter_creates_a_real_block(self):
        QTest.keyClick(self.code, Qt.Key_Tab)
        self.assertEqual(plain(self.code), "alpha\nbeta\ngamma")
        self.keys("A")
        QTest.keyClick(self.code, Qt.Key_Return, Qt.ShiftModifier)
        self.assertEqual(self.code.blockCount(), 4)
        self.assertEqual(self.code.textCursor().blockNumber(), 1)
