"""The canvas and the code are one document, whoever changes it."""
import unittest

from .testing import SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtCore import Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

from ..editor.drive import find_keys, wait
from .cards import ModelCard, read_model, write_model


class CodeTests(WindowCase):
    def test_what_is_typed_is_drawn(self):
        editor = self.window.source.editor
        editor.replace_all(SOURCE.replace('paste(tidy)', 'copy(tidy),\n        paste(tidy)'))
        wait(lambda: len(self.canvas.drawing.parts) == 3, what='drawing it')

    def test_one_undo_for_the_canvas_and_the_code(self):
        self.canvas.pick({'tidy'})
        self.press(Qt.Key_Delete)
        editor = self.window.source.editor
        wait(lambda: 'unstumble' not in editor.text(), what='showing it in the code')
        editor.replace_all(self.text.replace('paste(said)', 'copy(said)'))
        wait(lambda: 'copy' in self.text)
        for expected in 'paste(said),', 'paste(tidy),':
            self.press(Qt.Key_Z, Qt.ControlModifier)
            self.assertEqual(self.body[-1], expected)
        self.assertEqual(self.text, SOURCE)
        self.assertFalse(self.canvas.document.is_changed)

    def test_a_change_on_the_canvas_counts_before_the_editor_shows_it(self):
        self.canvas.document.replace(SOURCE.replace('tidy := unstumble(said),\n        paste(tidy)', 'paste(said)'))
        self.window.source.take()
        self.assertEqual(self.body, ['paste(said),'])
        self.assertTrue(self.window.save_all())
        self.assertIn('paste(said)', (self.home / 'main.py').read_text())

    def test_keys_that_are_still_on_their_way_are_saved_too(self):
        editor = self.window.source.editor
        editor.setFocus()
        for code, held, text in find_keys('Go# last<Esc>'):
            (
                QTest.keyClick(editor.surface, code, held)
                if not text.isprintable() or not text
                else QTest.keyClicks(editor.surface, text)
            )
        self.window.save_now()
        wait(lambda: (self.home / 'main.py').read_text().endswith('# last\n'), what='saving')

    def test_code_that_cannot_be_read_leaves_the_drawing_and_says_why(self):
        self.canvas.document.replace(SOURCE.replace('paste(tidy)', 'paste(tidy'))
        self.assertTrue(self.canvas.banner.isVisible())
        self.assertEqual(len(self.canvas.drawing.parts), 2)
        self.canvas.pick({'tidy'})
        self.press(Qt.Key_Delete)  # Nothing is written into code that could not be read.
        self.assertIn('unstumble', self.text)
        self.canvas.document.replace(SOURCE)
        self.assertFalse(self.canvas.banner.isVisible())

    def test_a_model_is_picked_on_the_canvas_and_in_the_code(self):
        self.canvas.document.replace(SOURCE.replace('unstumble(said)', "ask(said, model=Model('gpt-6-luna'))"))
        self.canvas.open_value('tidy', 'model')
        card = self.canvas.card
        self.assertIsInstance(card, ModelCard)
        card._set('effort', 'high')
        self.assertIn("model=Model('gpt-6-luna', effort='high')", self.text)
        source = self.window.source
        wait(lambda: 'high' in source.editor.text(), what='showing it in the code')
        row = next(place for place, line in enumerate(self.text.split('\n')) if 'Model(' in line)
        source._follow(row, self.text.split('\n')[row].index('Model(') + 3)
        source.use_chip()
        card = self.window.card
        self.assertIsInstance(card, ModelCard)
        card._choose(next(card.rows.item(row) for row in range(card.rows.count())
                          if card.rows.item(row).text() == 'claude-sonnet-5-6'))
        self.assertIn("model=Model('claude-sonnet-5-6', effort='high')", self.text)
        wait(lambda: 'claude-sonnet-5-6' in source.chip.text(), what='naming the new model below the code')

    def test_a_card_closes_when_someone_goes_on_elsewhere_but_nothing_typed_is_lost(self):
        self.canvas.document.replace(SOURCE.replace('unstumble(said)', "ask(said, model=Model('gpt-6-luna'))"))
        editor = self.window.source.editor
        self.canvas.setFocus()
        self.canvas.open_value('tidy', 'model')
        editor.setFocus()
        self.assertIsNone(self.canvas.card)
        self.assertTrue(editor.hasFocus() or editor.isAncestorOf(QApplication.focusWidget()))
        self.canvas.open_value('tidy', 'rules')
        QTest.keyClicks(self.canvas.card.field, 'Be brief')
        editor.setFocus()
        self.assertIn('Be brief', self.canvas.card.field.toPlainText())
        self.press(Qt.Key_Return, on=self.canvas.card.field)
        self.assertIn("rules='Be brief'", self.text)

    def test_enter_takes_a_model_and_is_done(self):
        self.canvas.document.replace(SOURCE.replace('unstumble(said)', "ask(said, model=Model('gpt-6-luna'))"))
        self.canvas.open_value('tidy', 'model')
        rows = self.canvas.card.rows
        self.press(Qt.Key_Down, on=rows)
        self.press(Qt.Key_Return, on=rows)
        self.assertIsNone(self.canvas.card)
        self.assertIn("model=Model('gpt-6.1-terra')", self.text)

    def test_a_constructor_is_read_and_written_the_same(self):
        for text in "Model('claude-haiku-5-5')", "Model('gpt-6.3-astra', effort='max', tier='standard')", (
                "Model('something/new', provider='openrouter')"):
            self.assertEqual(write_model(**read_model(text)), text)
        self.assertIsNone(read_model('Model(name=pick_one())'))


if __name__ == '__main__':
    unittest.main()
