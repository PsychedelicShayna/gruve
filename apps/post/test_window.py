import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QPoint, QPointF, Qt
    from PySide6.QtGui import QTextCursor
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication, QInputDialog, QLabel, QMessageBox
except ImportError:
    raise unittest.SkipTest("Qt is optional")

from ...shape.post.daily import MARK
from ...shape.post.folders import EXAMPLES, Home
from ...shape.post.running import pause
from ...shape.post.world import Model, Rehearsal
from . import theme
from .palette import WRITE, Palette
from .source import ModelForm, find_call, write_call
from .files import PATH as files_PATH
from .using import LAUNCHER, command_for
from .window import Window


def choose(menu, *wanted):
    """Trigger the entry of a menu that starts with the last of `wanted`, reached through the ones before."""
    for step in wanted[:-1]:
        menu = next(action for action in menu.actions() if action.text().startswith(step)).menu()
    action = next(action for action in menu.actions() if action.text().startswith(wanted[-1]))
    action.trigger()


def entries(menu):
    return [action.text() for action in menu.actions() if action.text()]


class WindowCase(unittest.TestCase):
    example = 'cleanup.py'

    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setStyleSheet(theme.STYLE)

    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix='gruve-post-')
        self.addCleanup(folder.cleanup)
        self.enterContext(patch.dict(os.environ, XDG_CONFIG_HOME=folder.name))
        self.home = Home(Path(folder.name) / 'post')
        self.home.ensure()
        self.window = Window(self.home)
        self.window.show()
        self.addCleanup(self.close)
        self.mine = self.window.files.new_from(EXAMPLES / self.example) if self.example else None

    def close(self):
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Discard):
            self.window.close()

    def text(self):
        return self.window.document.text

    def on_disk(self):
        return self.mine.read_text(encoding='utf-8')

    def write(self, name, text):
        path = self.home.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding='utf-8')
        self.window._files_changed(None)
        return path

    def run_it(self, said, real=False):
        """Try the graph on the canvas and wait for the run to end."""
        trying = self.window.trying
        trying.said.setPlainText(said)
        trying.real.setChecked(real)
        done = []
        trying.done.connect(done.append)
        trying.start()
        until = time.monotonic() + 10
        while not done and time.monotonic() < until:
            QTest.qWait(10)
        trying.done.disconnect(done.append)
        self.assertTrue(done, 'the run did not end')
        return done[0]


class StartTests(WindowCase):
    example = None

    def test_an_empty_folder_offers_one_thing_to_do_and_it_makes_a_file(self):
        window = self.window
        self.assertEqual((window.files.topLevelItemCount(), window.document), (0, None))
        self.assertFalse(window.start.isHidden())
        self.assertIn('No post-processor is open', window.canvas.hint)
        self.assertTrue(window.use_button.isHidden() and window.save_button.isHidden())
        self.assertTrue(window.right.isHidden())   # No file, no editor to type into.
        with patch.object(QInputDialog, 'getText', return_value=('cleanup', True)):
            QTest.mouseClick(window.start, Qt.LeftButton)
        made = self.home.root / 'cleanup.py'
        self.assertEqual(made.read_text(), '"""What this post-processor does with what you said."""\n\n'
                                           '(\n    pasted := heard | paste,\n)\n')
        self.assertEqual((window.document.path, list(window.canvas.nodes)), (made, ['heard', 'pasted']))
        self.assertEqual(window.source.toPlainText(), made.read_text())
        self.assertTrue(window.start.isHidden())
        self.assertFalse(window.right.isHidden())
        self.assertEqual([window.files.topLevelItem(0).text(0), window.files.current()], ['cleanup.py', made])
        self.assertEqual((window.state.text(), window.save_button.isEnabled(), window.use_button.isHidden()),
                         ('Saved', False, False))
        heard, pasted = window.canvas.nodes['heard'], window.canvas.nodes['pasted']
        self.assertLess(abs((heard.pos().y() + heard.height / 2) - (pasted.pos().y() + pasted.height / 2)), 6)  # One row.
        QTest.qWait(30)                                                # The source has just appeared beside the canvas,
        canvas = window.canvas                                         # and the graph is still all in view.
        self.assertTrue(canvas.mapToScene(canvas.viewport().rect()).boundingRect().contains(canvas.scene().itemsBoundingRect()))
        # The one edge shows a plus without being asked, as a node in between is what comes next. A click puts one there.
        (edge,) = canvas.edges
        self.assertTrue(edge.offers_plus())
        QTest.mouseClick(canvas.viewport(), Qt.LeftButton, pos=canvas.mapFromScene(edge.middle()))
        self.assertEqual(window.finder.findChild(QLabel).text(), 'Put a node between heard and pasted')
        window.finder.find.setText('strip')
        window.finder.accept_typed()
        self.assertIn('plain  := heard | strip_fillers,\n    pasted := plain | paste,', window.document.text)
        first, second = canvas.edges                                   # With more than one edge, the one under the pointer has it.
        QTest.mouseMove(canvas.viewport(), QPoint(4, 4))
        QTest.qWait(20)
        self.assertEqual((first.offers_plus(), second.offers_plus()), (False, False))
        QTest.mouseMove(canvas.viewport(), canvas.mapFromScene(second.middle()))
        QTest.qWait(20)
        self.assertEqual((first.offers_plus(), second.offers_plus()), (False, True))

    def test_a_name_that_cannot_be_used_or_is_taken_is_refused(self):
        window = self.window
        self.assertIsNone(window.files.new('graph', 'two words'))
        self.assertIn('cannot be used as a name', window.said[-1])
        self.assertEqual(window.files.new('graph', 'mine.py'), self.home.root / 'mine.py')   # The ending may be typed.
        self.assertIsNone(window.files.new('graph', 'mine'))
        self.assertIn('already mine.py', window.said[-1])
        # A post-processor is a node under its name: it may not hide a node every graph already has.
        self.assertIsNone(window.files.new('graph', 'tidy'))
        self.assertIn('tidy is already the name of something that comes with GRUVE', window.said[-1])
        self.assertIsNone(window.files.rename(self.home.root / 'mine.py', 'paste'))
        self.assertEqual(sorted(path.name for path in self.home.root.iterdir()), ['mine.py'])

    def test_an_example_is_copied_in_as_a_file_of_ones_own(self):
        window = self.window
        offered = entries(next(action for action in window.new_button.menu().actions()
                               if action.text() == 'New from an example').menu())
        self.assertEqual([entry.split()[0] for entry in offered],
                         ['cleanup', 'fastest', 'no_model', 'second_opinion', 'sort_it_out'])
        made = window.files.new_from(EXAMPLES / 'fastest.py')
        self.assertEqual((made, window.document.path), (self.home.root / 'fastest.py', made))
        self.assertEqual(window.files.new_from(EXAMPLES / 'fastest.py').name, 'fastest_1.py')
        self.assertTrue(window.add('upper', QPointF(0, 0), 'words'))   # Nothing about it is read-only.


class CanvasAndSourceTests(WindowCase):
    def test_a_post_processor_is_shown_as_a_graph_beside_its_source(self):
        window = self.window
        self.assertEqual(list(window.canvas.nodes), ['heard', 'words', 'cleaned', 'ready', 'pasted'])
        self.assertEqual(sorted(edge.key for edge in window.canvas.edges), [
            ('cleaned', None, 'ready'), ('heard', None, 'words'), ('ready', None, 'pasted'),
            ('words', None, 'cleaned'), ('words', None, 'ready')])
        self.assertEqual(window.source.toPlainText(), self.on_disk())
        self.assertIn('<b>cleanup.py</b>', window.crumb.text())
        self.assertEqual(window.canvas.nodes['ready'].gate, 'prefer')
        self.assertFalse(window.canvas.nodes['pasted'].is_result)      # The last node is what a graph gives: no mark for that.
        self.assertTrue(window.peek_panel.isHidden())

    def test_a_change_on_the_canvas_is_written_into_the_source_and_waits_for_save(self):
        before = self.on_disk()
        name = self.window.add('upper', QPointF(700, 300), 'words')
        self.assertEqual(name, 'loud')
        self.assertIn('loud    := words | upper,', self.text())
        self.assertEqual(self.window.source.toPlainText(), self.text())
        self.assertIn(('words', None, 'loud'), [edge.key for edge in self.window.canvas.edges])
        self.assertEqual(self.window.canvas.selection(), (['loud'], []))
        self.assertIn('loud=700,270', self.text())
        self.assertEqual(self.on_disk(), before)
        self.assertEqual((self.window.state.text(), self.window.save_button.isEnabled()), ('cleanup.py  not saved', True))
        self.assertIn('not saved', self.window.file_label.text())
        QTest.mouseClick(self.window.save_button, Qt.LeftButton)
        self.assertEqual(self.on_disk(), self.text())
        self.assertEqual((self.window.state.text(), self.window.save_button.isEnabled()), ('Saved', False))

    def test_any_python_that_is_a_node_can_be_placed(self):
        name = self.window.add('replace("teh", "the")', QPointF(700, 300), 'words')
        self.assertIn(f'{name} := words | replace("teh", "the"),', ' '.join(self.text().split()))
        before = self.text()
        self.assertIsNone(self.window.add('tidy(', QPointF(700, 400)))
        self.assertIsNone(self.window.add('no_such_node', QPointF(700, 400)))
        self.assertEqual(self.text(), before)
        self.assertIn("name 'no_such_node' is not defined", self.window.said[-1])

    def test_a_node_is_put_into_an_edge_and_what_is_behind_makes_room(self):
        window, canvas = self.window, self.window.canvas
        was = {name: item.pos().x() for name, item in canvas.nodes.items()}
        name = window.insert('strip_fillers', ('heard', None, 'words'))
        self.assertEqual(name, 'plain')
        self.assertIn('plain   := heard | strip_fillers,\n    words   := plain | tidy,', self.text())
        now = {name: item.pos().x() for name, item in canvas.nodes.items()}
        self.assertEqual(now['heard'], was['heard'])
        moved = {name: now[name] - was[name] for name in was}
        self.assertEqual(len({moved[name] for name in ('words', 'cleaned', 'ready', 'pasted')}), 1)
        self.assertGreater(moved['words'], 100)
        heard, plain, words = canvas.nodes['heard'], canvas.nodes['plain'], canvas.nodes['words']
        self.assertGreater(plain.pos().x(), heard.pos().x() + heard.width + 30)
        self.assertGreater(words.pos().x(), plain.pos().x() + plain.width + 30)
        self.assertEqual(canvas.selection(), (['plain'], []))

    def test_narrow_tile_keeps_source_and_graph_beside_the_tree(self):
        window = self.window
        window.resize(972, 791)
        QTest.qWait(20)
        self.assertLess(window.files.width(), window.width() // 5)
        self.assertGreater(window.source.width(), 300)
        self.assertGreater(window.canvas.width(), 400)

    def test_a_graph_that_grows_stays_in_view(self):
        window, canvas = self.window, self.window.canvas
        window.resize(1900, 900)
        QTest.qWait(20)
        canvas.center_on_graph()
        was = canvas.transform().m11()
        window.insert('upper', ('ready', None, 'pasted'))
        seen = canvas.mapToScene(canvas.viewport().rect()).boundingRect()
        for name in ('heard', 'loud', 'pasted'):
            self.assertTrue(seen.contains(canvas.nodes[name].sceneBoundingRect()), name)
        self.assertTrue(0.5 <= canvas.transform().m11() < was)   # Smaller, but still to be read.

    def test_edges_are_drawn_by_the_document_only(self):
        """A second edge into a node, a gate for it, and an edge that would loop."""
        window = self.window
        window.add('upper', QPointF(700, 300), 'words')
        window.canvas.connect_wanted.emit('cleaned', None, 'loud')
        self.assertIn('each(words, cleaned) | upper', self.text())
        window._canvas_menu(('node', 'loud'), QPoint(200, 200))
        choose(window.menu, 'When envelopes arrive', 'race')
        self.assertIn('race(words, cleaned) | upper', self.text())
        self.assertEqual(window.canvas.nodes['loud'].gate, 'race')
        before = self.text()
        window.canvas.connect_wanted.emit('pasted', None, 'words')
        self.assertEqual(self.text(), before)
        self.assertIn('lead back', window.said[-1])

    def test_an_edge_is_dragged_from_one_pin_to_another_node(self):
        window = self.window
        window.add('upper', QPointF(420, 330), 'words')
        canvas = window.canvas
        canvas.center_on_graph()
        QTest.qWait(20)
        source, target = canvas.nodes['cleaned'], canvas.nodes['loud']
        start = canvas.mapFromScene(source.mapToScene(source.out_point()))
        end = canvas.mapFromScene(target.mapToScene(QPointF(target.width / 2, target.height / 2)))
        view = canvas.viewport()
        QTest.mousePress(view, Qt.LeftButton, Qt.NoModifier, start)
        QTest.mouseMove(view, QPoint((start.x() + end.x()) // 2, (start.y() + end.y()) // 2), 10)
        QTest.mouseMove(view, end, 10)
        self.assertIs(canvas.wiring_target, target)
        QTest.mouseRelease(view, Qt.LeftButton, Qt.NoModifier, end, 10)
        self.assertIn('each(words, cleaned) | upper', self.text())

    def test_a_node_is_dragged_and_its_place_is_kept_in_the_file_once_saved(self):
        canvas = self.window.canvas
        canvas.center_on_graph()
        QTest.qWait(20)
        item = canvas.nodes['pasted']
        was = item.pos()
        start = canvas.mapFromScene(item.mapToScene(QPointF(40, 12)))
        view = canvas.viewport()
        QTest.mousePress(view, Qt.LeftButton, Qt.NoModifier, start)
        QTest.mouseMove(view, start + QPoint(30, 40), 10)
        QTest.mouseMove(view, start + QPoint(60, 80), 10)
        QTest.mouseRelease(view, Qt.LeftButton, Qt.NoModifier, start + QPoint(60, 80), 10)
        now = canvas.nodes['pasted'].pos()
        self.assertGreater(now.x(), was.x() + 20)
        self.assertGreater(now.y(), was.y() + 20)
        self.assertEqual((now.x() % 10, now.y() % 10), (0, 0))   # It snaps to the grid.
        before, after = self.on_disk().split('# layout:'), self.text().split('# layout:')
        self.assertEqual((before[0], f'pasted={int(now.x())},{int(now.y())}' in after[1]), (after[0], True))
        self.window.save()
        other = self.window.files.new('graph', 'other')
        self.window.open(self.mine)
        self.assertEqual(self.window.canvas.nodes['pasted'].pos(), now)
        self.assertTrue(other.is_file())

    def test_keys_and_double_clicks_on_the_canvas(self):
        window, canvas = self.window, self.window.canvas
        canvas.center_on_graph()
        QTest.qWait(20)
        empty = canvas.mapFromScene(QPointF(500, 330))
        QTest.mouseDClick(canvas.viewport(), Qt.LeftButton, Qt.NoModifier, empty)
        self.assertFalse(window.finder.isHidden())
        window.finder.find.setText('upp')
        window.finder.accept_typed()
        self.assertIn('loud    := unwired | upper,', self.text())   # Placed, and not wired to anything yet.
        self.assertEqual(self.window.document.layout['loud'], (500, 300))
        canvas.select_node('words')
        QTest.keyClick(canvas, Qt.Key_A)
        self.assertEqual(window.finder.findChild(QLabel).text(), 'Add a node fed by words')
        window.finder.close()
        canvas.select_node('loud')
        QTest.keyClick(canvas, Qt.Key_Delete)
        self.assertNotIn('loud', self.text())
        self.assertNotIn('loud', canvas.nodes)

        edge = next(edge for edge in canvas.edges if edge.key == ('ready', None, 'pasted'))
        canvas.scene().clearSelection()
        edge.setSelected(True)
        QTest.keyClick(canvas, Qt.Key_A)                        # With an edge selected the node goes into it.
        self.assertEqual(window.finder.findChild(QLabel).text(), 'Put a node between ready and pasted')
        window.finder.find.setText('sentences')
        window.finder.accept_typed()
        self.assertIn('prose   := ready | sentences,\n    pasted  := prose | paste,', self.text())
        middle = canvas.mapFromScene(next(e for e in canvas.edges if e.key == ('prose', None, 'pasted')).path().pointAtPercent(0.5))
        QTest.mouseDClick(canvas.viewport(), Qt.LeftButton, Qt.NoModifier, middle)
        self.assertEqual(window.finder.findChild(QLabel).text(), 'Put a node between prose and pasted')
        window.finder.close()

        canvas.select_node('prose')
        with patch.object(QInputDialog, 'getText', return_value=('whole', True)):
            QTest.keyClick(canvas, Qt.Key_F2)
        self.assertIn('whole   := ready | sentences,\n    pasted  := whole | paste,', self.text())
        self.assertEqual(canvas.selection(), (['whole'], []))

    def test_what_is_typed_in_the_source_is_drawn_on_the_canvas(self):
        window = self.window
        typed = self.text().replace('    pasted  := ready | paste,', '    loud    := ready | upper,\n    pasted  := loud | paste,')
        window.source.setPlainText(typed)
        window._flush_typing()
        self.assertIn('loud', window.canvas.nodes)
        self.assertIn(('loud', None, 'pasted'), [edge.key for edge in window.canvas.edges])
        self.assertNotEqual(self.on_disk(), typed)
        self.assertIn('not saved', window.file_label.text())
        window.save()
        self.assertEqual(self.on_disk(), typed)
        self.assertEqual(window.state.text(), 'Saved')

    def test_a_run_or_a_close_right_after_typing_is_of_what_was_typed(self):
        window = self.window
        log = self.home.root.parent / 'said.log'
        window.add(f'log({str(log)!r})', QPointF(0, 0), 'ready')
        logging = next(line for line in self.text().splitlines() if 'log(' in line)
        window.source.setPlainText(self.text().replace(logging + '\n', ''))   # The node is taken out, and at once:
        self.assertTrue(window._typing.isActive())
        self.run_it('hello there', real=True)
        self.assertFalse(log.exists())                                 # What is no longer in the source did not run.
        right = self.text()
        window.source.setPlainText(right.replace('| paste', '| past'))
        window._flush_typing()                                         # A slip: there is no graph to run now.
        self.assertFalse(window.trying.go.isEnabled())
        window.source.setPlainText(right)                              # Put right, and F5 pressed at once.
        done = []
        window.trying.done.connect(done.append)
        QTest.keyClick(window, Qt.Key_F5)
        until = time.monotonic() + 5
        while not done and time.monotonic() < until:
            QTest.qWait(10)
        self.assertEqual((bool(done), window.trying.pasted.toPlainText()), (True, 'hello there'))
        window.save()
        window.source.setPlainText(self.text() + '\n# a last thought\n')
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Cancel) as asked:
            self.assertFalse(window.close())
        asked.assert_called_once()
        self.assertIn('a last thought', self.text())

    def test_a_mistake_in_the_source_is_shown_and_can_be_put_right(self):
        window = self.window
        good = self.text()
        window.source.setPlainText(good.replace('heard | tidy', 'heard | tidyy'))
        window._flush_typing()
        self.assertFalse(window.problem.isHidden())
        self.assertIn("name 'tidyy' is not defined", window.problem.text())
        self.assertEqual(list(window.source.problem_lines), [good.split('\n').index('    words   := heard | tidy,') + 1])
        self.assertFalse(window.trying.go.isEnabled())
        self.assertEqual(self.on_disk(), good)
        self.assertTrue(window.canvas.stale)                   # The last graph that could be read stays, behind a veil.
        self.assertEqual(list(window.canvas.nodes), ['heard', 'words', 'cleaned', 'ready', 'pasted'])
        self.assertIsNone(window.add('upper', QPointF(0, 0)))  # And nothing on it can be changed, which would lose lines.
        self.assertIn('Put the source right first', window.said[-1])
        self.assertIn('tidyy', window.source.toPlainText())
        window.source.setPlainText(good)
        window._flush_typing()
        self.assertTrue(window.problem.isHidden())
        self.assertTrue(window.trying.go.isEnabled())
        self.assertFalse(window.canvas.stale)
        self.assertEqual(list(window.canvas.nodes), ['heard', 'words', 'cleaned', 'ready', 'pasted'])

    def test_rename_delete_undo_and_redo(self):
        window = self.window
        start = self.text()
        window._rename('ready', 'finished')
        self.assertIn('finished := prefer(cleaned, words) | no_trailing_space', self.text())
        self.assertIn('pasted   := finished | paste', self.text())
        self.assertEqual(window.canvas.selection(), (['finished'], []))
        window.canvas.remove_wanted.emit(['cleaned'], [])
        self.assertNotIn('cleaned', window.canvas.nodes)
        self.assertIn('finished := words | no_trailing_space', self.text())
        window.canvas.remove_wanted.emit(['words'], [])        # It stood in a row: what fed it feeds the next one.
        self.assertIn('finished := heard | no_trailing_space', self.text())
        for _ in range(3):
            window.undo()
        self.assertEqual((self.text(), window.state.text()), (start, 'Saved'))
        window.redo()
        self.assertIn('finished', window.canvas.nodes)


class CodeInViewTests(WindowCase):
    def lines(self, *wanted):
        """The line numbers of the lines of the source that start with each of `wanted`."""
        lines = self.text().split('\n')
        return [next(number for number, line in enumerate(lines, 1) if line.strip().startswith(start)) for start in wanted]

    def test_selecting_a_node_marks_where_it_is_placed_and_where_its_code_is(self):
        window = self.window
        placed, first = self.lines('ready', 'def no_trailing_space')
        window.canvas.select_node('ready')
        self.assertEqual(window.source.node_lines, [(placed, placed), (first, first + 2)])
        self.assertTrue(window.peek_panel.isHidden())        # Its code is in the file that is open: nothing more to show.
        window.canvas.scene().clearSelection()
        self.assertEqual(window.source.node_lines, [])

    def test_code_that_is_written_elsewhere_shows_under_the_source_without_being_asked_for(self):
        window = self.window
        window.canvas.select_node('words')
        self.assertFalse(window.peek_panel.isHidden())
        self.assertIn('<b>tidy</b>', window.peek_label.text())
        self.assertIn('the library that comes with GRUVE', window.peek_label.text())
        self.assertEqual(window.peek.toPlainText().split('\n')[:2], ["@node(kind='text')", 'def tidy(text):'])
        self.assertTrue(window.peek.isReadOnly())
        self.assertEqual(window.source.node_lines, [tuple(self.lines('words') * 2)])
        self.assertEqual(window.view, 'graph')               # The source stays on the file of the graph.
        window.canvas.select_node('pasted')
        self.assertIn('def paste(envelope):', window.peek.toPlainText())
        window.canvas.select_node('heard')
        self.assertTrue(window.peek_panel.isHidden())

    def test_a_copy_of_library_code_is_written_into_the_file_to_be_changed(self):
        window = self.window
        window.canvas.select_node('words')
        self.assertEqual((window.peek_action.text(), window.peek_action.isHidden()), ('Change a copy', False))
        QTest.qWait(20)   # The strip has just appeared: it is laid out when the window next draws.
        QTest.mouseClick(window.peek_action, Qt.LeftButton)
        self.assertIn("\n\n\n@node(kind='text')\ndef tidy(text):\n", self.text())
        self.assertTrue(window.peek_panel.isHidden())
        first = self.lines("@node(kind='text')")[0]
        self.assertEqual(window.source.node_lines[-1], (first, first + 3))
        self.assertEqual(window.source.textCursor().blockNumber() + 1, first)
        window.source.setPlainText(self.text().replace("return ' '.join(text.split())", "return text.strip().upper()"))
        window._flush_typing()
        self.assertEqual(self.run_it(' a b ')['words'].text, 'A B')
        window.canvas.select_node('pasted')                  # It reaches into the library: a copy would not run.
        self.assertTrue(window.peek_action.isHidden())
        window._canvas_menu(('node', 'pasted'), QPoint(200, 200))
        self.assertNotIn('Change a copy of its code', entries(window.menu))
        window._canvas_menu(('node', 'cleaned'), QPoint(200, 200))
        self.assertIn('Change a copy of its code', entries(window.menu))

    def test_a_mistake_in_a_file_beside_it_is_told_and_does_not_stop_the_graph(self):
        window = self.window
        broken = self.write('started.py', '(\n    pasted := heard | paste\n')
        self.assertEqual((window.problem.isVisible(), window.notice.isVisible(), window.trying.go.isEnabled()),
                         (False, True, True))
        self.assertIn('started.py:1  SyntaxError', window.notice.text())
        self.assertIn('cleanup.py does not use that file, and runs without it', window.notice.text())
        self.assertEqual(self.run_it('  hello   there ').result.text, 'Hello there.')
        QTest.mouseClick(window.notice, Qt.LeftButton)                 # A click goes to the mistake.
        self.assertEqual((window.view, window.buffer.path), ('file', broken))

    def test_a_run_says_when_it_used_another_file_as_saved_and_not_as_shown(self):
        window = self.window
        shared = self.write('shared.py', 'def loud(text):\n    return text.upper()\n')
        window.insert('loud', ('ready', None, 'pasted'))
        window.open_file(shared)
        window.source.setPlainText('def loud(text):\n    return text.upper() + "!"\n')
        window.open(self.mine)
        self.run_it('hello there')
        self.assertEqual(window.trying.pasted.toPlainText(), 'HELLO THERE.')
        self.assertIn('shared.py not saved: this run uses it as last saved', window.said[-1])
        window.save()
        said = len(window.said)
        self.run_it('hello there')
        self.assertEqual((window.trying.pasted.toPlainText(), len(window.said)), ('HELLO THERE.!', said))

    def test_a_node_from_another_file_shows_its_code_and_opens_that_file(self):
        window = self.window
        shared = self.write('house.py', 'def shout(text):\n    """Loud."""\n    return text.upper()\n')
        name = window.insert('shout', ('ready', None, 'pasted'))
        window.canvas.select_node(name)
        self.assertIn('is written in house.py', window.peek_label.text())
        self.assertEqual(window.peek.toPlainText(), 'def shout(text):\n    """Loud."""\n    return text.upper()')
        self.assertEqual(window.peek_action.text(), 'Open house.py')
        QTest.qWait(20)
        QTest.mouseClick(window.peek_action, Qt.LeftButton)
        self.assertEqual((window.view, window.buffer.path), ('file', shared))
        self.assertIn('house.py', window.file_label.text())
        self.assertFalse(window.to_graph.isHidden())
        window.source.setPlainText('def shout(text):\n    return text.upper() + "!"\n')
        self.assertEqual(window.state.text(), 'cleanup.py, house.py  not saved')
        window.save()                                        # One Save writes every file, and the graph follows.
        self.assertEqual((shared.read_text(), window.state.text()), ('def shout(text):\n    return text.upper() + "!"\n', 'Saved'))
        self.assertEqual(self.run_it('um hello')[name].text, 'HELLO.!')
        window.canvas.select_node('ready')                   # Looking at the graph again brings its source back.
        self.assertEqual(window.view, 'graph')
        self.assertEqual(window.source.toPlainText(), self.text())

    def test_the_cursor_on_a_line_of_the_source_selects_the_node(self):
        window = self.window

        def put_cursor_on(line):
            cursor = QTextCursor(window.source.document().findBlockByNumber(line - 1))
            with patch.object(type(window.source), 'hasFocus', return_value=True):
                window.source.setTextCursor(cursor)

        placed, written, said = self.lines('cleaned', 'return text.rstrip()', '"""Clean up')
        put_cursor_on(placed)
        self.assertEqual(window.canvas.selection(), (['cleaned'], []))
        put_cursor_on(written)                               # Inside a function: the node that uses it.
        self.assertEqual(window.canvas.selection(), (['ready'], []))
        put_cursor_on(said)                                  # A line that belongs to no node leaves it as it is.
        self.assertEqual(window.canvas.selection(), (['ready'], []))
        window.canvas.select_node('words')                   # Selecting on the canvas does not move the cursor.
        self.assertEqual(window.source.textCursor().blockNumber() + 1, said)

    def test_a_new_python_node_is_a_function_written_into_the_file(self):
        window = self.window
        window._insert_wanted(('ready', None, 'pasted'))
        window.finder.find.setText('fix_names')              # A name nothing has yet.
        self.assertEqual([window.finder.list.item(row).data(Qt.UserRole) for row in range(window.finder.list.count())], [WRITE])
        window.finder.accept_typed()
        self.assertIn('def fix_names(text):\n    """What this node does."""\n    return text\n\n\n(\n', self.text())
        self.assertIn('fix_names_1 := ready | fix_names,\n    pasted      := fix_names_1 | paste,', self.text())
        self.assertEqual(window.canvas.selection(), (['fix_names_1'], []))
        cursor = window.source.textCursor()
        self.assertEqual((cursor.block().text(), cursor.positionInBlock()), ('    return text', 4))
        window.source.setPlainText(self.text().replace('    return text\n\n\n(', '    return text.replace("groove", "GRUVE")\n\n\n('))
        window._flush_typing()
        self.assertEqual(self.run_it('um the groove is here')['fix_names_1'].text, 'The GRUVE is here.')

        with patch.object(QInputDialog, 'getText', return_value=('second', True)):
            window._canvas_menu(('canvas', QPointF(300, 400)), QPoint(200, 200))
            choose(window.menu, 'New Python node')
        self.assertIn('def second(text):', self.text())
        self.assertIn('second_1    := unwired | second,', self.text())
        with patch.object(QInputDialog, 'getText', return_value=('tidy', True)):
            self.assertIsNone(window.write_function(window._after(QPointF(0, 0))))
        self.assertIn('already something called tidy', window.said[-1])


class MenuTests(WindowCase):
    def test_a_right_click_offers_everything_that_can_be_done_there(self):
        window = self.window
        window._canvas_menu(('canvas', QPointF(300, 400)), QPoint(200, 200))
        self.assertEqual(entries(window.menu), ['Find a node, or type one…', 'Yours', 'Text', 'Models', 'Decisions',
                                                'Doing something', 'New Python node…', 'Show the whole graph'])
        yours = next(action.menu() for action in window.menu.actions() if action.text() == 'Yours')
        self.assertEqual([entry.split()[0] for entry in entries(yours)], ['no_trailing_space'])
        choose(window.menu, 'Text', 'upper')
        self.assertIn('loud    := unwired | upper,', self.text())
        self.assertEqual(window.document.layout['loud'], (300, 370))

        window.canvas.select_node('cleaned')
        window._canvas_menu(('node', 'cleaned'), QPoint(200, 200))
        self.assertEqual(entries(window.menu), ['Add after it', 'Rename…', 'Choose the model…', 'Used as a node, the graph gives this',
                                                'Change a copy of its code', 'Delete'])
        choose(window.menu, 'Add after it', 'Doing something', 'log')
        self.assertIn('logged  := cleaned | log("~/dictation.log"),', self.text())

        window._canvas_menu(('node', 'ready'), QPoint(200, 200))
        self.assertEqual(entries(window.menu), ['Add after it', 'Rename…', 'When envelopes arrive', 'Used as a node, the graph gives this', 'Delete'])
        choose(window.menu, 'Used as a node, the graph gives this')
        self.assertEqual((window.document.result, window.canvas.nodes['ready'].is_result), ('ready', True))
        self.assertEqual(self.text().split(')\n\n# layout')[0].split('\n')[-2:], ['    ready,', ''])

        window._canvas_menu(('edge', ('words', None, 'ready')), QPoint(200, 200))
        self.assertEqual(entries(window.menu), ['Put a node here', 'When envelopes arrive at ready', 'Delete this edge'])
        choose(window.menu, 'Put a node here', 'Text', 'lower')
        self.assertIn('small   := words | lower,', self.text())
        self.assertIn('ready   := prefer(cleaned, small) | no_trailing_space,', self.text())
        window._canvas_menu(('edge', ('small', None, 'ready')), QPoint(200, 200))
        choose(window.menu, 'Delete this edge')
        self.assertIn('ready   := cleaned | no_trailing_space,', self.text())

        window._canvas_menu(('node', 'heard'), QPoint(200, 200))
        self.assertEqual(entries(window.menu)[0], 'Find a node, or type one…')

    def test_the_gate_is_chosen_on_its_badge(self):
        window = self.window
        window._gate_menu('ready', QPoint(200, 200))            # A click on the gold badge.
        self.assertEqual([action.text().split()[0] for action in window.menu.actions()],
                         ['each', 'queue', 'first', 'race', 'prefer', 'gather'])
        self.assertEqual([action.text().split()[0] for action in window.menu.actions() if action.isChecked()], ['prefer'])
        choose(window.menu, 'first')
        self.assertIn('ready   := first(cleaned, words) | no_trailing_space', self.text())

    def test_the_model_is_chosen_in_its_form(self):
        window = self.window
        window.choose_model('cleaned', QPoint(300, 300))
        window.form.inputs['effort'].setCurrentText('high')
        window.form.inputs['name'].setCurrentText('openai/gpt-6-luna')
        window.form.close()
        self.assertIn('cleaned := words | rewrite(Model("openai/gpt-6-luna", effort="high")),', self.text())
        kind = window.add('judge', QPointF(0, 0), 'words')      # No Model is written there yet: the usual one is.
        window.choose_model(kind, QPoint(300, 300))
        window.form.inputs['name'].setCurrentText('openrouter/typesafe/jev-1.16')
        self.assertIn('judge("What is this?", ("yes", "no"), model=Model("openrouter/typesafe/jev-1.16"))', self.text())
        window.choose_model('words', QPoint(300, 300))
        self.assertEqual(window.said[-1], 'words asks no model.')

    def test_the_model_form_writes_the_constructor_again(self):
        text = 'cleaned := words | rewrite(Model("anthropic/claude-haiku-5-5", effort="low"), asset("x.md"))'
        start, end, made, values = find_call(text, text.index('claude'))
        self.assertEqual(text[start:end], 'Model("anthropic/claude-haiku-5-5", effort="low")')
        self.assertEqual(values, {'name': 'anthropic/claude-haiku-5-5', 'effort': 'low'})
        self.assertEqual(write_call(made, {**values, 'effort': 'high', 'thinking': True}),
                         'Model("anthropic/claude-haiku-5-5", effort="high", thinking=True)')
        self.assertEqual(write_call(made, {'name': 'openai/gpt-6-luna', 'effort': Model().effort}), 'Model("openai/gpt-6-luna")')
        self.assertIsNone(find_call(text, text.index('asset')))
        form = ModelForm(made, values)
        self.assertEqual(form.inputs['tier'].currentText(), 'default')
        self.assertFalse(form.inputs['tier'].isEnabled())
        said = []
        form.chosen.connect(said.append)
        form.inputs['name'].setCurrentText('openai/gpt-6-luna')
        self.assertEqual(said[-1], 'Model("openai/gpt-6-luna")')   # low is the usual effort, so it is not written.
        self.assertTrue(form.inputs['tier'].isEnabled())
        form.inputs['thinking'].setChecked(True)
        self.assertEqual(said[-1], 'Model("openai/gpt-6-luna", thinking=True)')
        form.inputs['tier'].setCurrentText('flex')
        form.inputs['name'].setCurrentText('anthropic/claude-haiku-5-5')
        self.assertEqual(form.inputs['tier'].currentText(), 'default')
        form.inputs['name'].setCurrentText('openai/gpt-6-luna')
        self.assertEqual(form.inputs['tier'].currentText(), 'flex')

    def test_names_are_offered_while_typing(self):
        self.write('system-prompt.md', 'Be brief.')
        source = self.window.source
        words, typed = source.words_for('    x := words | rew')
        self.assertEqual(typed, 'rew')
        self.assertIn('rewrite', words)
        self.assertIn('no_trailing_space', words)
        self.assertIn('words', words)
        self.assertEqual(source.words_for('    x := words | rewrite(Model("anth')[1], 'anth')
        self.assertIn('anthropic/claude-haiku-5-5', source.words_for('rewrite(Model("')[0])
        self.assertEqual(source.words_for('rewrite(Model("x", effort="')[0], list(Model.CHOICES['effort']))
        self.assertEqual(source.words_for('asset("sys'), (['system-prompt.md'], 'sys'))
        self.assertIn('with_', source.words_for('lambda envelope: envelope.')[0])

    def test_the_list_for_adding_finds_names_takes_python_and_offers_a_new_function(self):
        said, wanted = [], []
        palette = Palette(self.window._names(), None, 'Add a node fed by words')
        palette.chosen.connect(said.append)
        palette.write_wanted.connect(wanted.append)
        self.assertEqual(palette.list.item(palette.list.count() - 1).data(Qt.UserRole), WRITE)   # With nothing typed.
        palette.find.setText('repl')
        self.assertEqual(palette.list.item(0).data(Qt.UserRole), 'replace')
        palette.accept_typed()
        palette = Palette(self.window._names())
        palette.chosen.connect(said.append)
        palette.write_wanted.connect(wanted.append)
        palette.find.setText('lambda envelope: envelope')
        self.assertEqual(palette.list.count(), 0)
        palette.accept_typed()
        self.assertEqual(said, ['replace', 'lambda envelope: envelope'])
        self.assertEqual([palette.nodes[i][0] for i in range(3)], ['no_trailing_space', 'tidy', 'strip_fillers'])
        palette = Palette(self.window._names())
        palette.write_wanted.connect(wanted.append)
        palette.find.setText('tidy')                            # A name that is taken is not offered as a new one.
        self.assertNotIn(WRITE, [palette.list.item(row).data(Qt.UserRole) for row in range(palette.list.count())])
        palette.find.setText('brand_new')
        palette.accept_typed()
        self.assertEqual(wanted, ['brand_new'])


class TryingTests(WindowCase):
    def test_a_test_run_shows_what_would_be_pasted_and_what_every_node_gave(self):
        window = self.window
        self.assertEqual(window.trying.said.toPlainText(), '')    # No canned sample: the text is the user's.
        self.assertEqual(window.trying.out_caption.text(), 'WOULD PASTE')
        window.trying.real.setChecked(True)
        self.assertEqual(window.trying.out_caption.text(), 'PASTES')
        window.trying.real.setChecked(False)
        take = self.run_it('um so I think   we should uh ship it it today')
        self.assertEqual(take.result.text, 'So I think we should ship it today.')
        self.assertEqual((window.trying.out_caption.text(), window.trying.pasted.toPlainText()),
                         ('WOULD PASTE', 'So I think we should ship it today.'))
        shown = window.trying.text()
        self.assertIn("pasted  := Just('So I think we should ship it today.'", shown)
        self.assertIn("would paste 'So I think we should ship it today.'", shown)
        self.assertIn('a test', window.trying.status.text())
        self.assertEqual(window.canvas.nodes['pasted'].state, 'done')
        self.assertEqual(window.canvas.nodes['pasted'].value.text, 'So I think we should ship it today.')
        self.assertEqual({edge.state for edge in window.canvas.edges}, {'carried'})
        window.add('upper', QPointF(0, 0), 'words')              # The graph changed: that run is not its run any more.
        self.assertEqual((window.trying.text(), window.trying.pasted.toPlainText()), ('', ''))

    def test_for_real_programs_run_and_a_model_that_cannot_be_asked_fails_into_the_fallback(self):
        window = self.window
        log = self.home.root.parent / 'said.log'
        name = window.insert('through("tr a-z A-Z")', ('ready', None, 'pasted'))
        window.add(f'log({str(log)!r})', QPointF(0, 0), name)
        take = self.run_it('  hello   there ', real=True)
        self.assertEqual(take.steps['cleaned'].state, 'failed')   # This branch has no model client. `prefer` goes on.
        self.assertIn('no way to ask a model yet', take['cleaned'].why)
        self.assertEqual((window.trying.out_caption.text(), window.trying.pasted.toPlainText()), ('PASTES', 'HELLO THERE'))
        self.assertEqual(log.read_text(), 'HELLO THERE\n')
        self.assertIn("logged 'HELLO THERE'", window.trying.text())
        self.assertIn('for real', window.trying.status.text())
        self.assertEqual(window.canvas.nodes['cleaned'].state, 'failed')
        log.unlink()
        self.run_it('hello there')                                # A test again: the program runs, the log is only noted.
        self.assertEqual((window.trying.out_caption.text(), window.trying.pasted.toPlainText()), ('WOULD PASTE', 'HELLO THERE.'))
        self.assertFalse(log.exists())

    def test_a_run_that_pastes_nothing_says_so(self):
        window = self.window
        window.canvas.remove_wanted.emit(['pasted'], [])
        self.run_it('hello')
        self.assertEqual((window.trying.pasted.toPlainText(), window.trying.pasted.placeholderText()), ('', 'It pasted nothing.'))

    def test_a_run_can_be_stopped(self):
        window, trying = self.window, self.window.trying
        window.files.new_from(EXAMPLES / 'second_opinion.py')
        # Give Qt time to receive the running state even on a busy desktop.
        self.enterContext(patch.object(Rehearsal, '_wait', lambda world, model: pause(10)))
        done = []
        trying.done.connect(done.append)
        trying.start()
        until = time.monotonic() + 3
        while window.canvas.nodes['luna'].state != 'running' and not done and time.monotonic() < until:
            QTest.qWait(5)
        self.assertEqual(trying.go.text(), 'Stop')
        self.assertEqual(window.canvas.nodes['luna'].state, 'running')
        stop = time.monotonic()
        trying.toggle()
        until = time.monotonic() + 5
        while not done and time.monotonic() < until:
            QTest.qWait(10)
        self.assertTrue(done, 'the run did not stop')
        self.assertEqual(done[0].steps['luna'].state, 'cancelled')
        self.assertEqual(done[0].steps['final'].state, 'skipped')
        self.assertLess(time.monotonic() - stop, 0.5)
        self.assertEqual(trying.go.text(), 'Run  F5')

    def test_a_decision_can_be_told_what_to_answer_in_a_test(self):
        window = self.window
        window.files.new_from(EXAMPLES / 'sort_it_out.py')
        take = self.run_it('the weather is fine today')
        self.assertEqual((take.steps['prose'].state, take.steps['order'].state), ('done', 'skipped'))
        window._canvas_menu(('node', 'kind'), QPoint(200, 200))
        told = next(action.menu() for action in window.menu.actions() if action.text() == 'In a test, answer')
        self.assertEqual(entries(told), ['what the stand-in picks', 'prose', 'command', 'note'])
        choose(window.menu, 'In a test, answer', 'note')
        take = self.run_it('the weather is fine today')
        self.assertEqual((take.steps['prose'].state, take.steps['told'].state), ('skipped', 'done'))
        self.assertEqual(window.canvas.nodes['prose'].state, 'skipped')
        self.assertIn("would log 'weather is fine today'", window.trying.text())
        self.assertEqual(window.trying.pasted.placeholderText(), 'It pasted nothing.')

    def test_two_pastes_explain_the_join_and_point_to_the_inner_step(self):
        window = self.window
        self.write('inner.py', '(loud := heard | upper, pasted := loud | paste,)\n')
        outer = self.write('outer.py', '(made := heard | inner, again := made | paste,)\n')
        window.open(outer)
        pane = window.trying
        for real, caption in ((False, 'WOULD JOIN 2 PASTES'), (True, 'JOINS 2 PASTES')):
            self.run_it('hello there', real=real)
            self.assertEqual(pane.out_caption.text(), caption)
            self.assertIn('made/pasted', pane.out_caption.toolTip())
            self.assertIn('again', pane.out_caption.toolTip())
            self.assertEqual(pane.pasted.toPlainText(), 'HELLO THEREHELLO THERE')
        window.open(self.mine)
        self.run_it('another note')
        self.assertEqual(pane.out_caption.text(), 'WOULD PASTE')
        self.assertFalse(pane.out_caption.toolTip())

    def test_a_post_processor_inside_another_is_one_node_that_can_be_entered(self):
        window = self.window
        outer = self.write('outer.py', '(\n    made := heard | cleanup,\n    loud := made | upper,\n)\n')
        window.open(outer)
        self.assertEqual(window.canvas.nodes['made'].kind, 'graph')
        window.canvas.select_node('made')
        self.assertIn('is the post-processor cleanup.py', window.peek_label.text())
        self.assertEqual(window.peek_action.text(), 'Open cleanup.py')
        take = self.run_it('um hello there')
        QTest.qWait(20)
        self.assertEqual((take.result.text, window.trying.pasted.toPlainText()), ('HELLO THERE.', 'Hello there.'))
        QTest.mouseClick(window.peek_action, Qt.LeftButton)
        self.assertEqual(window.document.path, self.mine)
        self.assertFalse(window.back.isHidden())
        self.assertEqual(window.canvas.nodes['pasted'].state, 'done')   # What it did inside the outer run.
        self.assertEqual(window.canvas.nodes['words'].value.text, 'um hello there')
        self.assertIn('pasted  := Just(', window.trying.text())         # The list shows the inner run too,
        self.assertNotIn('loud', window.trying.text())                  # and nothing of the outer one.
        window.go_back()
        self.assertEqual(window.document.path, outer)
        self.assertTrue(window.back.isHidden())
        self.assertIn('loud  := Just(', window.trying.text())
        window.open(self.mine)
        self.assertEqual(window.trying.text(), '')                      # Opened by itself, it has not run.


class FilesTests(WindowCase):
    def rows(self):
        return [item.data(0, Qt.UserRole).relative_to(self.home.root).as_posix() for item in self.window.files._items()]

    def test_the_tree_is_the_folder_and_a_folder_is_only_a_folder(self):
        window, files = self.window, self.window.files
        folder = files.new('folder', 'work')
        self.assertEqual(sorted(self.rows()), ['cleanup.py', 'work'])
        self.assertEqual(window.document.path, self.mine)             # A folder is not opened: there is nothing in it to show.
        files.setCurrentItem(next(item for item in files._items() if item.data(0, Qt.UserRole) == folder))
        self.assertEqual(window.document.path, self.mine)
        made = files.new('graph', 'tickets')                          # It goes where the selection is.
        self.assertEqual((made, window.document.path), (folder / 'tickets.py', made))
        self.assertIn('work</span>', window.crumb.text())
        nodes = files.new('node', 'shout', self.home.root)
        self.assertEqual((nodes.read_text(), window.view, window.buffer.path),
                         ('def shout(text):\n    """What this node does."""\n    return text\n', 'file', nodes))
        self.assertEqual(window.document.path, made)                  # The graph stays on the canvas beside it.
        note = files.new('text', 'prompt.md', self.home.root)
        self.assertEqual(window.buffer.path, note)
        kinds = {item.data(0, Qt.UserRole).name: item.toolTip(0).split('\n')[1] for item in files._items()}
        self.assertEqual(kinds['tickets.py'], 'A post-processor.')
        self.assertTrue(kinds['shout.py'].startswith('Python that gives nodes'))
        self.assertTrue(kinds['prompt.md'].startswith('Text.'))
        window.open(made)
        self.assertTrue(window.add('shout', QPointF(0, 0), 'heard'))  # A file above gives its nodes to the ones below.

    def test_move_rename_duplicate_and_delete_are_done_to_the_files(self):
        window, files = self.window, self.window.files
        folder = files.new('folder', 'work')
        files.move_into(self.mine, folder)
        moved = folder / 'cleanup.py'
        self.assertEqual((moved.is_file(), self.mine.exists(), window.document.path), (True, False, moved))
        renamed = files.rename(moved, 'tidy_up')                      # The ending stays if none is typed.
        self.assertEqual((renamed, window.document.path), (folder / 'tidy_up.py', folder / 'tidy_up.py'))
        files.duplicate(renamed)
        self.assertEqual(sorted(self.rows()), ['work', 'work/tidy_up.py', 'work/tidy_up_1.py'])
        files.move_into(folder, folder)
        self.assertIn('cannot be moved into itself', window.said[-1])
        files.delete(folder / 'tidy_up_1.py')
        files.delete(folder)
        self.assertEqual((self.rows(), window.document), ([], None))
        self.assertFalse(window.start.isHidden())
        self.assertEqual(len(list((self.home.root / '.trash').iterdir())), 2)   # Deleted is moved aside, not destroyed.

    def test_what_is_not_saved_goes_with_a_file_that_is_renamed_or_moved(self):
        window, files = self.window, self.window.files
        window.add('upper', QPointF(0, 0), 'words')
        prompt = files.new('text', 'prompt.md')
        window.source.setPlainText('typed and not saved')
        renamed = files.rename(self.mine, 'tidied')
        self.assertEqual((window.document.path, window.document.unsaved), (renamed, True))
        self.assertIn('loud', window.canvas.nodes)
        self.assertNotIn('loud', renamed.read_text())                  # A rename is not a save.
        window.undo()                                                  # And what was done before it can still be undone.
        self.assertNotIn('loud', window.canvas.nodes)
        window.redo()
        files.new('folder', 'work', folder=self.home.root)
        files.move_into(renamed, self.home.root / 'work')
        files.move_into(prompt, self.home.root / 'work')
        kept = files.rename(self.home.root / 'work', 'kept')           # A folder takes what is open from it along.
        self.assertEqual(sorted(held.path.relative_to(kept).as_posix() for held in window.unsaved()),
                         ['prompt.md', 'tidied.py'])
        window.save()
        self.assertIn('loud', (kept / 'tidied.py').read_text())
        self.assertEqual((kept / 'prompt.md').read_text(), 'typed and not saved')
        self.assertEqual(sorted(path.name for path in self.home.root.rglob('*') if path.is_file()), ['prompt.md', 'tidied.py'])

    def test_f2_renames_the_file_that_is_chosen_in_the_tree(self):
        files = self.window.files
        files.select(self.mine)
        with patch.object(QInputDialog, 'getText', return_value=('tidied', True)) as asked:
            QTest.keyClick(files, Qt.Key_F2)
        self.assertEqual((asked.call_args.kwargs['text'], self.window.document.path.name), ('cleanup.py', 'tidied.py'))

    def test_the_menu_of_a_row_and_of_the_folder(self):
        files = self.window.files
        nodes = self.write('house.py', 'def shout(text):\n    return text.upper()\n')
        self.assertEqual(entries(files.menu_for(self.mine))[:4], ['Use…', 'Duplicate', 'Rename…', 'Delete'])
        self.assertEqual(entries(files.menu_for(nodes))[:3], ['Duplicate', 'Rename…', 'Delete'])
        self.assertEqual(entries(files.menu_for(None)), ['New post-processor…', 'New from an example', 'New file of nodes…',
                                                        'New text file…', 'New folder…'])
        self.assertEqual(self.window.document.path, self.mine)        # A right-click on a row does not open it.

    def test_a_real_right_click_chooses_a_row_without_opening_it_and_the_mark_returns(self):
        window, files = self.window, self.window.files
        other = files.new('graph', 'other')
        window.open(self.mine)
        row = next(item for item in files._items() if item.data(0, files_PATH) == other)
        spot = files.visualItemRect(row).center()
        QTest.mouseClick(files.viewport(), Qt.RightButton, Qt.NoModifier, spot)
        files._menu(spot)
        self.assertEqual((files.current(), window.document.path), (other, self.mine))   # Chosen for the menu, not opened.
        files.menu.close()
        QTest.qWait(20)
        self.assertEqual(files.current(), self.mine)                  # The mark is on the file that is shown again.
        QTest.mouseClick(files.viewport(), Qt.LeftButton, Qt.NoModifier, spot)
        self.assertEqual(window.document.path, other)                 # A left click opens.


class SavingAndUsingTests(WindowCase):
    def test_closing_asks_about_what_is_not_saved(self):
        window = self.window
        before = self.on_disk()
        window.add('upper', QPointF(0, 0), 'words')
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Cancel) as asked:
            self.assertFalse(window.close())
        self.assertIn('cleanup.py', asked.call_args.args[2])
        self.assertEqual((window.isVisible(), self.on_disk()), (True, before))
        with (patch.object(QMessageBox, 'question', return_value=QMessageBox.Save),
              patch.object(Path, 'write_text', side_effect=OSError('No space left on device'))):
            self.assertFalse(window.close())                           # It could not be saved: the window stays.
        self.assertEqual((window.isVisible(), bool(window.unsaved()), window.said[-1]),
                         (True, True, 'No space left on device'))
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Save):
            self.assertTrue(window.close())
        self.assertEqual(self.on_disk(), self.text())
        again = Window(Home(self.home.root))
        self.addCleanup(again.close)
        again.open(self.mine)
        self.assertIn('loud', again.canvas.nodes)
        with patch.object(QMessageBox, 'question') as asked:
            self.assertTrue(again.close())
        asked.assert_not_called()

    def test_save_asks_before_recreating_a_deleted_graph_and_its_unsaved_prompt(self):
        window = self.window
        window.add('upper', QPointF(0, 0), 'words')
        graph = self.text()
        prompt = window.files.new('text', 'prompt.md')
        window.source.setPlainText('Keep the stars')
        prompt.unlink()
        self.mine.unlink()
        window.look_again()
        self.assertEqual(self.text(), graph)
        self.assertEqual(window.source.toPlainText(), 'Keep the stars')
        self.assertEqual({held.path for held in window.unsaved()}, {prompt, self.mine})
        self.assertIn('prompt.md', window.said[-1])
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Cancel) as asked:
            window.save()
        self.assertIn('cleanup.py', asked.call_args.args[2])
        self.assertFalse(prompt.exists() or self.mine.exists())
        self.assertEqual(len(window.unsaved()), 2)
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Save):
            window.save()
        self.assertEqual((self.on_disk(), prompt.read_text(), window.unsaved()), (graph, 'Keep the stars', []))

    def test_recovering_a_prompt_does_not_overwrite_a_file_that_reappeared(self):
        window = self.window
        prompt = window.files.new('text', 'prompt.md')
        window.source.setPlainText('my draft')
        prompt.unlink()
        self.mine.unlink()            # A clean graph can go away without taking the prompt with it.
        window.look_again()
        self.assertIsNone(window.document)
        self.assertEqual(window.source.toPlainText(), 'my draft')

        def another_save(*args):
            prompt.write_text('saved elsewhere')
            return QMessageBox.Save
        with patch.object(QMessageBox, 'question', side_effect=another_save):
            window.save()
        self.assertEqual((prompt.read_text(), window.buffer.text), ('saved elsewhere', 'my draft'))
        self.assertTrue(window.buffer.unsaved)

    def test_a_file_that_another_program_changed_is_read_again_and_not_written_over_unasked(self):
        window = self.window
        elsewhere = self.on_disk().replace('ready | paste', 'ready | lower | paste')
        self.assertNotEqual(elsewhere, self.on_disk())
        self.mine.write_text(elsewhere)                                # Another editor saves the file.
        (self.home.root / 'made-elsewhere.py').write_text('(heard | paste,)\n')
        window.look_again()                                            # As when the window comes to the front again.
        self.assertEqual((self.text(), window.state.text()), (elsewhere, 'Saved'))
        self.assertIn('made-elsewhere.py', [item.text(0) for item in window.files._items()])
        window.add('upper', QPointF(0, 0), 'words')                    # Changed here and not saved, and then there too.
        here = self.text()
        self.mine.write_text(elsewhere + '# a note made elsewhere\n')
        window.look_again()
        self.assertEqual(self.text(), here)
        self.assertIn('another program has changed the file', window.said[-1])
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Cancel) as asked:
            window.save()
        self.assertIn('cleanup.py', asked.call_args.args[2])
        self.assertEqual((self.on_disk(), self.text()), (elsewhere + '# a note made elsewhere\n', here))
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Discard):
            window.save()                                              # The file as it is on disk is taken.
        self.assertEqual((self.text(), window.state.text()), (elsewhere + '# a note made elsewhere\n', 'Saved'))
        self.assertNotIn('loud', window.canvas.nodes)
        window.undo()                                                  # What was here is one undo away,
        self.assertEqual(self.text(), here)
        with patch.object(QMessageBox, 'question', return_value=QMessageBox.Save):
            window.save()                                              # and can be written over the other after all.
        self.assertEqual((self.on_disk(), window.state.text()), (here, 'Saved'))
        with patch.object(QMessageBox, 'question') as asked:
            window.add('lower', QPointF(0, 90), 'words')
            window.save()                                              # Nobody else has touched it: nothing is asked.
        asked.assert_not_called()

    def test_the_last_run_stays_on_the_canvas_unless_a_file_the_graph_may_use_changed_elsewhere(self):
        window, shown = self.window, lambda: (self.window.canvas.nodes['pasted'].state, self.window.trying.pasted.toPlainText())
        (self.home.root / 'work').mkdir()
        window.look_again()
        self.run_it('hello there')
        self.assertEqual(shown(), ('done', 'Hello there.'))
        (self.home.root / 'work' / 'notes.txt').write_text('made elsewhere')   # Not a place this graph takes names from.
        window.look_again()
        self.assertEqual(shown(), ('done', 'Hello there.'))
        window.files.new('folder', 'more', folder=self.home.root)      # Nor does a change in the tree take the run away.
        self.assertEqual(shown(), ('done', 'Hello there.'))
        (self.home.root / 'shared.py').write_text('def loud(text):\n    return text.upper()\n')
        window.look_again()                                            # This one it may use: the run is not shown as current.
        self.assertEqual(shown(), ('waiting', ''))

    def test_use_finds_gruves_folder_but_waits_for_an_explicit_write(self):
        presets = self.home.root.parent / 'gruve' / 'presets'
        presets.mkdir(parents=True)
        self.window.use(self.mine)
        using = self.window.using
        self.addCleanup(using.close)
        self.assertEqual(using.folder.text(), str(presets))
        QTest.keyClick(using.folder, Qt.Key_Return)
        self.assertEqual(list(presets.iterdir()), [])
        QTest.mouseClick(using.write, Qt.LeftButton)
        self.assertTrue((presets / 'cleanup.post.py').is_file())

    def test_use_gives_the_command_and_writes_the_files_for_dictation(self):
        window = self.window
        window.add('upper', QPointF(0, 0), 'words')
        QTest.mouseClick(window.use_button, Qt.LeftButton)
        using = window.using
        self.addCleanup(using.close)
        self.assertEqual(using.command.toPlainText(), f"printf '%s' 'some text' | {LAUNCHER} run {self.mine}")
        QTest.mouseClick(using.copy, Qt.LeftButton)
        self.assertEqual((QApplication.clipboard().text(), using.copy.text()), (using.command.toPlainText(), 'Copied'))
        self.assertTrue(os.access(LAUNCHER, os.X_OK))
        self.assertIn('not saved', using.findChild(QLabel, 'notice').text())
        self.assertEqual(using.write.text(), 'Write cleanup.post.py there')
        QTest.mouseClick(using.write, Qt.LeftButton)
        self.assertEqual(using.told.text(), 'Name the folder first.')
        there = self.home.root.parent / 'gruve-presets'
        using.folder.setText(str(there))
        QTest.mouseClick(using.write, Qt.LeftButton)
        self.assertIn('is not a folder', using.told.text())
        there.mkdir()
        QTest.mouseClick(using.write, Qt.LeftButton)
        self.assertEqual(sorted(entry.name for entry in there.iterdir()), ['cleanup.editor.py', 'cleanup.post.py'])
        self.assertIn('Choose “cleanup” as the post-processor in GRUVE', using.told.text())
        self.assertIn(MARK, (there / 'cleanup.post.py').read_text())
        self.assertIn(repr(str(self.mine)), (there / 'cleanup.editor.py').read_text())
        using.close()
        window.use(self.mine)                                         # The folder is remembered for the next one.
        self.assertEqual(window.using.folder.text(), str(there))
        window.using.close()
        self.assertNotIn('.gruve-folder', [item.text(0) for item in window.files._items()])
        # Dictation runs the file by its path. Renaming it says what dictation is left with.
        renamed = window.files.rename(self.mine, 'tidied')
        self.assertEqual(renamed.name, 'tidied.py')
        self.assertIn(f'GRUVE dictation still has cleanup.post.py in {there}, which ran cleanup.py', window.said[-1])
        window.files.rename(renamed, 'again')                         # Nothing runs tidied.py: nothing to say.
        self.assertNotIn('tidied', window.said[-1])
        again = window.files.rename(self.home.root / 'again.py', 'cleanup')
        QTest.mouseClick(window.use_button, Qt.LeftButton)            # In use once more, and then moved with its folder.
        QTest.mouseClick(window.using.write, Qt.LeftButton)
        window.using.close()
        window.files.new('folder', 'work', folder=self.home.root)
        window.files.move_into(again, self.home.root / 'work')
        self.assertIn('which ran cleanup.py', window.said[-1])

    def test_the_command_names_the_home_for_a_file_in_a_folder_below_it(self):
        inner = self.write('work/tickets.py', '(heard | paste,)\n')
        self.assertEqual(command_for(self.home, inner), f'{LAUNCHER} run {inner} --home {self.home.root}')


if __name__ == '__main__':
    unittest.main()
