"""Files that move, come and go while the window is open."""
import unittest

from .testing import NAMES, SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtCore import Qt
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication

from ...shape.nodes.shelf import LIBRARY
from .cards import NameCard


class FolderTests(WindowCase):
    source = SOURCE.replace('import *\n', 'import *\nfrom mine.words.names import fix\n').replace('unstumble', 'fix')

    def test_a_file_moves_and_what_uses_it_follows(self):
        self.window.move_file(self.home / 'words/names.py', self.home / 'corrections.py')
        self.assertIn('from mine.corrections import fix', (self.home / 'main.py').read_text())
        self.assertIn('from mine.corrections import fix', self.text)
        self.run_it('jason works')
        self.assertEqual(self.bench.last['words'], 'JSON works')

    def test_a_click_on_a_file_leaves_the_keyboard_there(self):
        tree = self.window.folder
        row = next(item for item in tree._walk() if tree.find_path(item) == self.home / 'main.py')
        QTest.mouseClick(tree.viewport(), Qt.LeftButton, Qt.NoModifier, tree.visualItemRect(row).center())
        self.assertTrue(tree.hasFocus())
        self.press(Qt.Key_F2, on=tree)
        self.assertIsInstance(self.window.card, NameCard)
        self.window.card.close_card()
        self.press(Qt.Key_Return, on=tree)
        self.assertTrue(self.canvas.hasFocus())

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
        self.window.make('.py', self.home / 'plain.py')
        self.assertFalse(self.window.source.back.isVisible())
        self.window.make('graph', self.home / 'fresh.py')
        self.assertEqual(self.canvas.name, 'fresh')
        self.window.copy_to_mine(LIBRARY / 'examples/never_lose_words.py')
        self.assertEqual(self.canvas.name, 'never_lose_words')
        self.assertTrue(self.canvas.can_change)
        self.window.delete(self.home / 'fresh.py')
        self.assertFalse((self.home / 'fresh.py').exists())
        trashed = next((self.home / '.gruve/trash').rglob('fresh.py'))
        self.window.shelf.restore(trashed)
        self.assertTrue((self.home / 'fresh.py').exists())

    def test_a_file_without_a_graph_has_its_source_and_runs(self):
        self.window.open(self.home / 'words/names.py')
        self.assertFalse(self.canvas.isVisible())
        self.assertFalse(self.window.view_buttons['graph'].isEnabled())
        self.assertEqual(self.window.source.path, self.home / 'words/names.py')
        self.run_it('jason')
        self.assertEqual(self.bench.last['words'], 'JSON')
        self.assertFalse(self.window.source.back.isVisible())
        self.window.open(self.home / 'prompts/short.md')
        self.assertEqual(self.window.source.back.text(), 'Back to names.py')
        self.window.source.back.click()
        self.assertEqual(self.window.source.path, self.home / 'words/names.py')
        self.window.open(self.home / 'main.py')
        self.assertTrue(self.canvas.isVisible())

    def test_the_source_shows_what_is_selected(self):
        source = self.window.source
        self.canvas.setFocus()
        self.canvas.pick({'tidy'})
        self.assertEqual((source.path, source.title.text()), (self.home / 'words/names.py', 'fix'))
        self.assertTrue(self.canvas.hasFocus())  # To look is not to go there.
        self.canvas.pick({'paste'})
        self.assertEqual(source.path, LIBRARY / 'acts.py')
        self.assertTrue(source.editor.read_only)
        source.back.click()
        self.assertEqual(source.path, self.home / 'main.py')
        self.click(self.at('tidy'), twice=True)
        self.assertEqual(source.path, self.home / 'words/names.py')
        self.assertTrue(source.isAncestorOf(QApplication.focusWidget()))
        self.assertEqual(self.canvas.name, 'main')

    def test_a_new_file_never_replaces_one_that_is_there(self):
        for name in 'Main.py', 'main.py', 'MAIN .py':
            self.window.make('graph', self.home / name)
            self.assertEqual((self.home / 'main.py').read_text(), self.source, name)

    def test_what_waits_for_a_click_does_not_outlive_a_move(self):
        self.canvas.document.replace(self.source.replace('paste(tidy)', "append(tidy, file='log.md')"))
        self.window.save_all()
        (self.home / 'log.md').write_text('')
        self.run_it('hello')
        self.assertTrue(self.bench.acts)
        self.window.move_file(self.home / 'log.md', self.home / 'kept.md')
        self.assertEqual(self.bench.acts, [])
        self.assertIn("file='kept.md'", self.text)

    def test_the_source_lets_go_of_a_node_that_is_gone(self):
        self.canvas.setFocus()
        self.canvas.document.replace(self.source.replace('paste(tidy)', 'cut := trim(tidy)'))
        self.canvas.pick({'cut'})
        self.assertEqual(self.window.source.title.text(), 'trim')
        self.canvas.document.undo(-1)
        self.assertEqual(self.window.source.path, self.home / 'main.py')
        self.canvas.setFocus()
        self.canvas.pick({'tidy'})
        self.canvas.group('both')
        self.canvas.pick({next(part.id for part in self.canvas.drawing.parts if part.calls == 'both')})
        self.assertEqual(self.window.source.title.text(), 'both')
        self.canvas.document.undo(-1)
        QApplication.processEvents()
        self.assertNotEqual(self.window.source.title.text(), 'both')

    def test_a_function_that_becomes_a_graph_is_drawn(self):
        self.window.open(self.home / 'words/names.py')
        document = self.window.find_document(self.home / 'words/names.py')
        document.replace(NAMES.replace('return said.replace("jason", "JSON")', 'return (a := trim(said), a)[-1]'))
        self.assertTrue(self.canvas.isVisible())
        self.assertIn('a', self.canvas.pieces)
        document.replace(document.text.replace('def fix', 'def correct'))
        self.assertEqual((self.window.levels[0].name, self.canvas.name), ('correct', 'correct'))

    def test_only_what_is_on_disk_has_a_row(self):
        tree = self.window.folder
        rows = {tree.find_path(item) for item in tree._walk()}
        mine = {path for path in self.home.rglob('*') if '.gruve' not in path.parts}
        self.assertEqual({path for path in rows if path.is_relative_to(self.home)}, mine)
        self.assertTrue(all(path.exists() for path in rows))


if __name__ == '__main__':
    unittest.main()
