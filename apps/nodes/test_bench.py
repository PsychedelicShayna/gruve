"""Running from the window: what it shows, what it waits with, and what it does on a click."""
import time
import unittest

from .testing import NAMES, SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtWidgets import QApplication, QLabel, QPushButton

from ..editor.drive import wait

LOGGED = SOURCE.replace('paste(tidy)', "append(tidy, file='log.md'),\n        tidy")
ASKING = SOURCE.replace('unstumble(said)', "ask(said, 'Be brief.')")
SLOW = SOURCE.replace('unstumble(said)', "command(said, run='sleep 50; cat')")


class BenchTests(WindowCase):
    @property
    def shown(self):
        return ' '.join(label.text() for label in self.bench.area.widget().findChildren(QLabel))

    def find_button(self, text):
        return next(button for button in self.bench.area.widget().findChildren(QPushButton) if button.text() == text)

    def test_a_run_shows_what_every_node_did(self):
        self.run_it('um so so it works')
        self.assertIn('So it works.', self.shown)
        paste = next(part.id for part in self.canvas.drawing.parts if part.calls == 'paste')
        self.assertEqual(self.canvas.pieces['tidy'].state.text, 'So it works.')
        self.assertEqual(self.canvas.pieces[paste].state.act, 'paste')
        self.assertEqual({wire.phase for wire in self.canvas.wires}, {'carried'})
        self.find_button('Copy').click()
        self.assertEqual(QApplication.clipboard().text(), 'So it works.')

    def test_what_would_leave_waits_for_a_click(self):
        self.canvas.document.replace(LOGGED)
        self.run_it('um hello')
        self.assertFalse((self.home / 'log.md').exists())
        self.assertEqual(self.shown.count('Hello.'), 1)  # Once, although it goes to two places.
        self.find_button('Add to log.md').click()
        wait(lambda: any(event.get('is_done') for event in self.bench.acts), 10, 'adding it')
        self.assertEqual((self.home / 'log.md').read_text(), 'Hello.\n')
        self.assertFalse(self.find_button('Added to log.md').isEnabled())
        self.assertTrue(self.canvas.states['append'].is_done)
        self.assertEqual((self.home / 'main.py').read_text(), SOURCE)  # It ran without having been saved.

    def test_what_cannot_be_done_says_why(self):
        self.canvas.document.replace(LOGGED)
        self.run_it('um hello')
        (self.home / 'log.md').mkdir()
        self.find_button('Add to log.md').click()
        wait(lambda: 'Is a directory' in self.shown, 10, 'the reason')

    def test_no_model_is_asked_unless_it_is_wanted(self):
        self.canvas.document.replace(ASKING)
        self.run_it('um hello')
        self.assertEqual(self.bench.last['words'], 'um hello')
        self.assertIn('No model or program was asked', self.shown)
        self.assertEqual(self.canvas.pieces['tidy'].state.facts['not_asked'], True)

    def test_no_program_is_run_unless_it_is_wanted(self):
        self.canvas.document.replace(SOURCE.replace('unstumble(said)', "command(said, run='tee side.txt | rev')"))
        self.run_it('abc')
        self.assertEqual((self.bench.last['words'], (self.home / 'side.txt').exists()), ('abc', False))
        self.find_button('Ask them').click()
        wait(lambda: not self.bench.is_running, 20, 'the run')
        self.assertEqual((self.bench.last['words'], (self.home / 'side.txt').exists()), ('cba', True))

    def test_a_text_that_is_not_saved_counts(self):
        self.canvas.document.replace(SOURCE.replace(
            '@node', "@node\ndef add(said, rules: str | Text = Text('prompts/short.md')):\n"
            "    return f'{said} {rules}'\n\n\n@node").replace('unstumble(said)', 'add(said)'))
        self.window.find_document(self.home / 'prompts/short.md').replace('Not saved.')
        self.run_it('um')
        self.assertEqual(self.bench.last['words'], 'um Not saved.')

    def test_it_can_be_stopped(self):
        self.canvas.document.replace(SLOW)
        self.bench.asks.setChecked(True)
        self.bench.start()
        wait(lambda: self.canvas.states.get('tidy') and self.canvas.states['tidy'].phase == 'running', 20)
        wait(lambda: self.canvas.pieces['tidy'].state.took > .2, what='counting the seconds')
        began = time.monotonic()
        self.bench.toggle()
        self.assertLess(time.monotonic() - began, 2)
        self.assertFalse(self.bench.is_running)
        self.assertEqual(self.canvas.states['tidy'].phase, 'let go')

    def test_an_error_in_a_node_is_shown_on_it(self):
        self.canvas.document.replace(SOURCE.replace('unstumble(said)', 'fix(said)').replace(
            'import *\n', 'import *\nfrom mine.words.names import fix\n'))
        (self.home / 'words/names.py').write_text(NAMES.replace('said.replace("jason", "JSON")', 'said.nothing()'))
        self.run_it()
        self.assertIn("no attribute 'nothing' (line 7)", self.shown)
        self.assertEqual(self.canvas.pieces['tidy'].state.phase, 'failed')


if __name__ == '__main__':
    unittest.main()
