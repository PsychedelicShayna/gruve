"""Rehearsals and real runs, started from the window."""
import time
import unittest

from .testing import NAMES, SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.

from ...shape.nodes.shelf import LIBRARY
from ..editor.drive import wait
from .window import find_effects


class BenchTests(WindowCase):
    def test_a_rehearsal_shows_what_every_node_did(self):
        self.rehearse('um so so it works')
        self.assertEqual(self.bench.texts, ['So it works.'])
        paste = next(part.id for part in self.canvas.drawing.parts if part.calls == 'paste')
        self.assertEqual(self.canvas.pieces['tidy'].state.text, 'So it works.')
        self.assertEqual(self.canvas.pieces[paste].state.act, 'paste')
        self.assertFalse(self.canvas.pieces[paste].state.is_real)
        self.assertEqual({wire.phase for wire in self.canvas.wires}, {'carried'})

    def test_it_runs_what_is_on_screen_without_saving(self):
        self.canvas.document.replace(SOURCE.replace('paste(tidy)', "append(tidy, file='log.md')"))
        self.rehearse()
        self.assertIn('would append to log.md', self.bench.result.toPlainText())
        self.assertEqual((self.home / 'main.py').read_text(), SOURCE)
        self.assertFalse((self.home / 'log.md').exists())

    def test_for_real_it_happens(self):
        self.canvas.document.replace(SOURCE.replace('paste(tidy)', "append(tidy, file='log.md')"))
        self.bench.words.setPlainText('um hello')
        self.bench.start(for_real=True)
        wait(lambda: not self.bench.is_running, 20)
        self.assertEqual((self.home / 'log.md').read_text(), 'Hello.\n')

    def test_what_would_leave_is_listed_before_it_does(self):
        path = LIBRARY / 'examples/second_opinion.py'
        self.assertEqual(find_effects(self.window.shelf, path, 'second_opinion'), [
            'Your words are sent to gpt-6-luna', 'Your words are sent to claude-sonnet-5-6',
            'Text is pasted into the window in front', 'Text is added to what-was-chosen.md'])

    def test_a_pretended_answer_is_used_and_kept(self):
        self.canvas.pick({'tidy'})
        about = self.window.about
        about.answer.setText('pretended words')
        about.seconds.setValue(0)
        about.is_pretending.setChecked(True)
        self.rehearse()
        self.assertEqual(self.bench.texts, ['pretended words'])
        self.assertEqual(
            self.window.shelf.recall('pretend'), {'main.py:main': {'tidy': {'seconds': 0, 'text': 'pretended words'}}}
        )

    def test_it_can_be_stopped(self):
        self.canvas.pick({'tidy'})
        self.window._keep_pretend('tidy', {'seconds': 50})
        self.bench.start()
        wait(lambda: self.canvas.states.get('tidy') and self.canvas.states['tidy'].phase == 'running', 20)
        wait(lambda: self.canvas.pieces['tidy'].state.took > .2, what='counting the seconds')
        began = time.monotonic()
        self.bench.toggle()
        self.assertLess(time.monotonic() - began, 2)
        self.assertFalse(self.bench.is_running)
        self.assertEqual(self.canvas.states['tidy'].phase, 'let go')

    def test_an_error_in_a_node_is_shown_on_it(self):
        self.window.open(self.home / 'words/names.py')
        self.canvas.document.replace(NAMES.replace('said.replace("jason", "JSON")', 'said.nothing()'))
        self.rehearse()
        self.assertIn("no attribute 'nothing'", self.bench.result.toPlainText())
        self.assertEqual(self.canvas.pieces['fix'].state.phase, 'failed')


if __name__ == '__main__':
    unittest.main()
