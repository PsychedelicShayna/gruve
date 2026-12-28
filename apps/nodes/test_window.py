"""The window around the graph: how it begins, what is in view, and putting a file to use while dictating."""
import unittest

from .testing import WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtWidgets import QPushButton

from ..editor.drive import wait
from .start import Start


class EmptyFolderTests(WindowCase):
    def fill(self):
        """Nothing is there, as when someone opens it for the first time."""

    def test_it_begins_with_nothing_and_says_how(self):
        window = self.window
        self.assertEqual(window.pages.currentWidget(), window.start)
        self.assertFalse(window.use.isVisible())
        self.assertEqual([path.name for path in self.home.iterdir() if path.name != '.gruve'], [])
        window.make('graph', self.home / 'tasks.py')
        self.assertEqual((window.pages.currentWidget(), self.canvas.name), (window.work, 'tasks'))
        self.run_it('hello')
        self.assertEqual(self.bench.last['words'], 'hello')
        window.delete(self.home / 'tasks.py')
        self.assertEqual(window.pages.currentWidget(), window.start)

    def test_an_example_is_copied_to_begin_with(self):
        button = next(button for button in self.window.findChild(Start).findChildren(QPushButton)
                      if button.text() == 'never_lose_words.py')
        button.click()
        self.assertEqual(self.canvas.document.path, self.home / 'never_lose_words.py')
        self.assertTrue(self.canvas.can_change)


class ViewTests(WindowCase):
    def find_shown(self):
        return self.canvas.isVisible(), self.window.source.isVisible()

    def test_graph_source_or_both(self):
        for name, shown in ('graph', (True, False)), ('source', (False, True)), ('both', (True, True)):
            self.window.view_buttons[name].click()
            self.assertEqual(self.find_shown(), shown, name)

    def test_a_text_opens_next_to_the_graph(self):
        self.window.set_view('graph')
        self.window.open(self.home / 'prompts/short.md')
        self.assertEqual((self.find_shown(), self.canvas.name), ((True, True), 'main'))
        self.window.source.back.click()
        self.assertEqual(self.window.source.path, self.home / 'main.py')

    def test_what_came_of_the_words_stays_on_the_graph(self):
        self.run_it('um hello')
        self.window.open(self.home / 'prompts/short.md')
        self.window.open(self.home / 'main.py')
        self.assertEqual(self.bench.last['words'], 'Hello.')
        self.window.open(self.home / 'words/names.py')
        self.window.open(self.home / 'main.py')
        self.assertEqual(self.bench.last, {})


class DictationTests(WindowCase):
    def choose(self, text):
        self.window.use.click()
        button = next(button for button in self.window.card.findChildren(QPushButton) if button.text() == text)
        self.window.message.hide()
        button.click()  # What was typed until now counts, so the source is asked first.
        wait(self.window.message.isVisible, what='the answer')

    @property
    def used(self):
        return self.window.dictation.used

    def test_it_is_used_and_no_longer_used(self):
        self.window.dictation.presets.presets.joinpath('mine').mkdir()
        self.window.dictation.use('mine')
        self.window._look_at_dictation()
        self.canvas.document.replace(self.source + '\n# more\n')
        self.choose('Save and use it')
        self.assertEqual((self.used, self.window.use.text()), ('main.post.py', 'In use in dictation'))
        self.assertTrue((self.home / 'main.py').read_text().endswith('# more\n'))
        self.choose('Stop using it')
        self.assertEqual((self.used, self.window.use.text()), ('mine', 'Use in dictation…'))
        self.choose('Take it out of the menu')
        self.assertEqual([path.name for path in (self.gruve / 'presets').iterdir()], ['mine'])

    def test_it_follows_a_file_and_goes_with_it(self):
        self.choose('Use it')
        self.window.move_file(self.home / 'main.py', self.home / 'words/first.py')
        self.assertEqual(self.window.dictation.entries(), {'main.post.py': f'{self.home}/words/first.py:main'})
        self.assertEqual(self.window.use.text(), 'In use in dictation')
        self.window.delete(self.home / 'words/first.py')
        self.assertEqual((self.used, self.window.dictation.entries()), ('', {}))

    def test_it_goes_back_to_what_was_there_before_any_of_them(self):
        self.window.dictation.presets.presets.joinpath('mine').mkdir()
        self.window.dictation.use('mine')
        self.choose('Use it')
        self.window.open(self.home / 'words/names.py')
        self.choose('Use it')
        self.assertEqual(self.used, 'fix.post.py')
        self.choose('Stop using it')
        self.assertEqual(self.used, 'mine')
        self.window.open(self.home / 'main.py')
        self.choose('Use it')
        self.window.open(self.home / 'words/names.py')
        self.choose('Take it out of the menu')
        self.assertEqual(self.used, 'main.post.py')  # That one was not in use.
        self.window.open(self.home / 'main.py')
        self.choose('Take it out of the menu')
        self.assertEqual(self.used, 'mine')

    def test_without_a_gruve_it_says_so(self):
        (self.gruve / 'presets').rmdir()
        self.window.use.click()
        texts = {button.text() for button in self.window.card.findChildren(QPushButton)}
        self.assertEqual(texts, {'Copy'})  # Only the command for a shell is left.


if __name__ == '__main__':
    unittest.main()
