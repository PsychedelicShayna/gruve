"""Files that move, come and go while the window is open."""
import unittest

from .testing import NAMES, SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtCore import Qt

from ...shape.nodes.shelf import LIBRARY


class FolderTests(WindowCase):
    source = SOURCE.replace('import *\n', 'import *\nfrom mine.words.names import fix\n').replace('unstumble', 'fix')

    def test_a_file_moves_and_what_uses_it_follows(self):
        self.window.move_file(self.home / 'words/names.py', self.home / 'corrections.py')
        self.assertIn('from mine.corrections import fix', (self.home / 'main.py').read_text())
        self.assertIn('from mine.corrections import fix', self.text)
        self.run_it('jason works')
        self.assertEqual(self.bench.last['words'], 'JSON works')

    def test_nothing_moves_under_unsaved_changes(self):
        self.canvas.document.replace(self.source + '\n# more\n')
        self.window.move_file(self.home / 'words/names.py', self.home / 'corrections.py')
        self.assertTrue((self.home / 'words/names.py').exists())
        self.assertTrue(self.window.save_all())
        self.assertTrue((self.home / 'main.py').read_text().endswith('# more\n'))

    def test_what_another_program_wrote_is_not_lost(self):
        self.canvas.document.replace(self.source + '\n# mine\n')
        (self.home / 'main.py').write_text(self.source + '\n# theirs\n')
        self.assertFalse(self.window.save_all())
        self.assertIn('# theirs', (self.home / 'main.py').read_text())
        self.assertTrue(self.window.save_all())  # Asked twice, it was meant.
        self.assertIn('# mine', (self.home / 'main.py').read_text())

    def test_new_copied_deleted_and_back(self):
        self.window.make('nodes', self.home / 'fresh.py')
        self.assertEqual(self.canvas.name, 'fresh')
        self.window.copy_to_mine(LIBRARY / 'examples/never_lose_words.py')
        self.assertEqual(self.canvas.name, 'never_lose_words')
        self.assertTrue(self.canvas.can_change)
        self.window.delete(self.home / 'fresh.py')
        self.assertFalse((self.home / 'fresh.py').exists())
        trashed = next((self.home / '.gruve/trash').rglob('fresh.py'))
        self.window.shelf.restore(trashed)
        self.assertTrue((self.home / 'fresh.py').exists())

    def test_a_node_that_is_code_is_shown_from_outside(self):
        self.window.open(self.home / 'words/names.py')
        self.assertTrue(self.canvas.is_outside)
        self.assertEqual(set(self.canvas.pieces), {'said', 'fix', ''})
        self.canvas.pick({'fix'})
        self.press(Qt.Key_Delete)
        self.assertEqual(self.text, NAMES)
        self.run_it('jason')
        self.assertEqual(self.bench.last['words'], 'JSON')

    def test_a_double_click_on_code_goes_to_its_code(self):
        self.click(self.at('tidy'), twice=True)
        self.assertEqual(self.window.source.path, self.home / 'words/names.py')
        self.assertEqual(self.canvas.name, 'main')
        self.window.source.back.click()
        self.assertEqual(self.window.source.path, self.home / 'main.py')


if __name__ == '__main__':
    unittest.main()
