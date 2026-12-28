import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QPoint, QPointF, Qt
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication, QLabel
except ImportError:
    raise unittest.SkipTest("Qt is optional")

from ...shape.post.folders import EXAMPLES, Home
from ...shape.post.world import Model
from . import theme
from .palette import Palette
from .source import ModelForm, Source, find_call, write_call
from .window import Window


class WindowCase(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setStyleSheet(theme.STYLE)

    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix='gruve-post-')
        self.addCleanup(folder.cleanup)
        self.home = Home(Path(folder.name) / 'post')
        self.home.ensure()
        self.window = Window(self.home)
        self.window.show()
        self.addCleanup(self.window.close)
        self.mine = self.home.root / 'cleanup' / 'graph.py'
        self.window.open(self.mine)

    def text(self):
        return self.window.document.text

    def on_disk(self):
        return self.mine.read_text(encoding='utf-8')

    def run_it(self, said):
        """Try the graph on the canvas and wait for the run to end."""
        trying = self.window.trying
        trying.said.setPlainText(said)
        trying.pace.setCurrentIndex(2)
        done = []
        trying.done.connect(done.append)
        trying.start()
        until = time.monotonic() + 10
        while not done and time.monotonic() < until:
            QTest.qWait(10)
        trying.done.disconnect(done.append)
        self.assertTrue(done, 'the run did not end')
        return done[0]


class CanvasAndSourceTests(WindowCase):
    def test_a_graph_is_shown_on_the_canvas_in_the_source_and_in_the_bar(self):
        window = self.window
        self.assertEqual(list(window.canvas.nodes), ['heard', 'words', 'cleaned', 'ready', 'pasted'])
        self.assertEqual(sorted(edge.key for edge in window.canvas.edges), [
            ('cleaned', None, 'ready'), ('heard', None, 'words'), ('ready', None, 'pasted'),
            ('words', None, 'cleaned'), ('words', None, 'ready')])
        self.assertEqual(window.source.toPlainText(), self.on_disk())
        self.assertIn('cleanup', window.crumb.text())
        self.assertEqual(window.canvas.nodes['ready'].gate, 'prefer')
        self.assertTrue(window.canvas.nodes['pasted'].is_result)

    def test_a_node_added_on_the_canvas_is_written_into_the_source_and_the_file(self):
        name = self.window.add('upper', QPointF(700, 300), 'words')
        self.assertEqual(name, 'loud')
        self.assertIn('loud    := words | upper,', self.text())
        self.assertEqual(self.on_disk(), self.text())
        self.assertEqual(self.window.source.toPlainText(), self.text())
        self.assertIn('loud', self.window.canvas.nodes)
        self.assertIn(('words', None, 'loud'), [edge.key for edge in self.window.canvas.edges])
        self.assertEqual(self.window.canvas.selection(), (['loud'], []))
        self.assertIn('loud=700,270', self.text())

    def test_any_python_that_is_a_node_can_be_placed(self):
        name = self.window.add('replace("teh", "the")', QPointF(700, 300), 'words')
        self.assertIn(f'{name} := words | replace("teh", "the"),', ' '.join(self.text().split()))
        before = self.text()
        self.assertIsNone(self.window.add('tidy(', QPointF(700, 400)))
        self.assertIsNone(self.window.add('no_such_node', QPointF(700, 400)))
        self.assertEqual(self.text(), before)
        self.assertIn("name 'no_such_node' is not defined", self.window.said[-1])

    def test_edges_are_drawn_by_the_document_only(self):
        """A second edge into a node, a gate for it, and an edge that would loop."""
        window = self.window
        window.add('upper', QPointF(700, 300), 'words')
        window.canvas.connect_wanted.emit('cleaned', None, 'loud')
        self.assertIn('each(words, cleaned) | upper', self.text())
        window.canvas.select_node('loud')
        self.assertEqual(window.inspector.title.text(), 'NODE')
        self.assertFalse(window.inspector.gates.isHidden())
        window.inspector.gate_wanted.emit('loud', 'race')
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

    def test_a_node_is_dragged_and_its_place_is_kept_in_the_file(self):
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
        self.assertIn(f'pasted={int(now.x())},{int(now.y())}', self.on_disk())
        self.window.open(EXAMPLES / 'plain.py')
        self.window.open(self.mine)
        self.assertEqual(self.window.canvas.nodes['pasted'].pos(), now)

    def test_keys_and_a_double_click_on_the_canvas(self):
        window, canvas = self.window, self.window.canvas
        canvas.center_on_graph()
        QTest.qWait(20)
        empty = canvas.mapFromScene(QPointF(500, 330))
        QTest.mouseDClick(canvas.viewport(), Qt.LeftButton, Qt.NoModifier, empty)
        self.assertFalse(window.palette.isHidden())
        window.palette.find.setText('upp')
        window.palette.accept_typed()
        self.assertIn('loud    := unwired | upper,', self.text())   # Placed, and not wired to anything yet.
        self.assertEqual(self.window.document.layout['loud'], (500, 300))
        canvas.select_node('words')
        QTest.keyClick(canvas, Qt.Key_A)
        self.assertIn('fed by words', window.palette.findChild(QLabel).text())
        window.palette.close()
        canvas.select_node('loud')
        QTest.keyClick(canvas, Qt.Key_Delete)
        self.assertNotIn('loud', self.text())
        self.assertNotIn('loud', canvas.nodes)

    def test_the_menus_offer_what_can_be_done_and_do_it(self):
        window = self.window

        def choose(menu, wanted):
            action = next(action for action in menu.actions() if action.text().startswith(wanted))
            action.trigger()
            menu.close()

        window._gate_menu('ready', QPoint(200, 200))            # A click on the gold badge.
        self.assertEqual([action.text().split()[0] for action in window.menu.actions()],
                         ['each', 'queue', 'first', 'race', 'prefer', 'gather'])
        self.assertEqual([action.text().split()[0] for action in window.menu.actions() if action.isChecked()], ['prefer'])
        choose(window.menu, 'first')
        self.assertIn('ready   := first(cleaned, words) | no_trailing_space', self.text())

        window._canvas_menu(('node', 'ready'), QPoint(200, 200))
        choose(window.menu, 'Give this as the result')
        self.assertEqual(window.document.result, 'ready')
        self.assertEqual(self.text().split('\n')[11:13], ['    ready,', ')'])   # The last element is what a graph gives.
        window._canvas_menu(('edge', ('words', None, 'ready')), QPoint(200, 200))
        choose(window.menu, 'Delete this edge')
        self.assertIn('ready   := cleaned | no_trailing_space', self.text())

        mine = [action.text() for action in window.files.menu_for(self.mine.parent).actions() if action.text()]
        self.assertEqual(mine[-4:], ['Use for dictation', 'Duplicate', 'Rename…', 'Delete'])
        theirs = [action.text() for action in window.files.menu_for(EXAMPLES / 'fastest').actions() if action.text()]
        self.assertEqual(theirs[-1], 'Duplicate into post')
        self.assertNotIn('Delete', theirs)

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
        window.canvas.select_node('ready')
        window.inspector.name.setText('finished')
        window.inspector.name.editingFinished.emit()
        self.assertIn('finished := prefer(cleaned, words) | no_trailing_space', self.text())
        self.assertIn('pasted   := finished | paste', self.text())
        self.assertEqual(window.canvas.selection(), (['finished'], []))
        window.canvas.remove_wanted.emit(['cleaned'], [])
        self.assertNotIn('cleaned', window.canvas.nodes)
        self.assertIn('finished := words | no_trailing_space', self.text())
        window.undo()
        window.undo()
        self.assertEqual(self.text(), start)
        self.assertEqual(self.on_disk(), start)
        window.redo()
        self.assertIn('finished', window.canvas.nodes)

    def test_moving_a_node_changes_only_the_layout_line(self):
        before = self.text()
        self.window.canvas.moved.emit({'words': (260.0, 200.0)})
        after = self.text()
        self.assertEqual(before.split('# layout:')[0], after.split('# layout:')[0])
        self.assertIn('words=260,200', after)
        self.assertEqual(self.on_disk(), after)


class TryingTests(WindowCase):
    def test_a_run_fills_the_tuple_the_canvas_and_the_inspector(self):
        window = self.window
        take = self.run_it('um so I think   we should uh ship it it today')
        self.assertEqual(take.result.text, 'So I think we should ship it today.')
        shown = window.trying.text()
        self.assertIn("pasted  := Just('So I think we should ship it today.'", shown)
        self.assertIn("would paste 'So I think we should ship it today.'", shown)
        self.assertEqual(window.canvas.nodes['pasted'].state, 'done')
        self.assertEqual(window.canvas.nodes['pasted'].value.text, 'So I think we should ship it today.')
        self.assertEqual({edge.state for edge in window.canvas.edges}, {'carried'})
        window.canvas.select_node('cleaned')
        self.assertIn('So I think we should ship it today.', window.inspector.value.text())
        self.assertIn('anthropic/claude-haiku-5-5', window.inspector.value.text())
        window.canvas.scene().clearSelection()
        edge = next(edge for edge in window.canvas.edges if edge.key == ('words', None, 'ready'))
        edge.setSelected(True)
        self.assertEqual(window.inspector.title.text(), 'EDGE')
        self.assertIn('It carried', window.inspector.value.text())

    def test_a_run_can_be_stopped(self):
        window, trying = self.window, self.window.trying
        window.open(EXAMPLES / 'fastest')
        trying.pace.setCurrentIndex(0)       # As slow as the real models: the first answers after half a second.
        done = []
        trying.done.connect(done.append)
        trying.start()
        QTest.qWait(120)
        self.assertEqual(trying.go.text(), 'Stop')
        self.assertEqual(window.canvas.nodes['luna'].state, 'running')
        trying.toggle()
        until = time.monotonic() + 5
        while not done and time.monotonic() < until:
            QTest.qWait(10)
        self.assertTrue(done, 'the run did not stop')
        self.assertEqual(done[0].steps['luna'].state, 'cancelled')
        self.assertEqual(done[0].steps['final'].state, 'skipped')
        self.assertLess(done[0].seconds, 0.5)
        self.assertEqual(trying.go.text(), 'Run  F5')

    def test_a_decision_can_be_told_what_to_answer_and_a_graph_inside_can_be_entered(self):
        window = self.window
        window.open(EXAMPLES / 'sort_it_out')
        take = self.run_it('the weather is fine today')
        self.assertEqual(take.steps['prose'].state, 'done')
        self.assertEqual(take.steps['order'].state, 'skipped')
        window.canvas.select_node('kind')
        self.assertFalse(window.inspector.answer_row.isHidden())
        window.inspector.answer_chosen.emit('kind', 'note')
        take = self.run_it('the weather is fine today')
        self.assertEqual(take.steps['prose'].state, 'skipped')
        self.assertEqual(take.steps['spoken'].state, 'done')
        self.assertEqual(window.canvas.nodes['prose'].state, 'skipped')
        window.inspector.answer_chosen.emit('kind', None)
        self.run_it('the weather is fine today')
        window.show_definition('prose')
        self.assertEqual(window.document.path, EXAMPLES / 'fastest' / 'graph.py')
        self.assertFalse(window.back.isHidden())
        self.assertEqual(window.canvas.nodes['final'].state, 'done')   # What it did inside the outer run.
        self.assertEqual(window.canvas.nodes['words'].value.text, 'the weather is fine today')
        self.assertIn('final := Just(', window.trying.text())          # The list shows the inner run too,
        self.assertNotIn('kind', window.trying.text())                 # and nothing of the outer one.
        window.go_back()
        self.assertEqual(window.document.path, EXAMPLES / 'sort_it_out' / 'graph.py')
        self.assertTrue(window.back.isHidden())
        self.assertEqual(window.canvas.nodes['prose'].state, 'done')
        self.assertIn('kind   := Just(', window.trying.text())
        window.open(self.mine)
        self.assertEqual(window.trying.text(), '')                     # This graph has not run.


class FilesTests(WindowCase):
    def test_an_example_cannot_be_changed_until_it_is_duplicated(self):
        window = self.window
        window.open(EXAMPLES / 'fastest')
        before = (EXAMPLES / 'fastest' / 'graph.py').read_text(encoding='utf-8')
        self.assertTrue(window.source.isReadOnly())
        self.assertIsNone(window.add('upper', QPointF(0, 0), 'words'))
        self.assertIn('Duplicate', window.said[-1])
        window._duplicate()
        self.assertEqual(window.document.path, self.home.root / 'fastest' / 'graph.py')
        self.assertFalse(window.source.isReadOnly())
        self.assertEqual(window.add('upper', QPointF(0, 0), 'words'), 'loud')
        self.assertEqual((EXAMPLES / 'fastest' / 'graph.py').read_text(encoding='utf-8'), before)

    def test_a_file_of_nodes_is_edited_and_the_graph_follows(self):
        window = self.window
        window.show_definition('ready')
        nodes = self.home.root / 'cleanup' / 'no_trailing_space.py'
        self.assertEqual(window.buffer.path, nodes)
        self.assertEqual(window.document.path, self.mine)      # The canvas keeps its graph.
        window.source.setPlainText(window.source.toPlainText() + '\n\ndef shout(text):\n    """Loud."""\n    return text.upper() + "!"\n')
        self.assertIn('not saved', window.file_label.text())
        window.save()
        self.assertIn('def shout', nodes.read_text(encoding='utf-8'))
        self.assertIn('shout', window.document.loaded.names)
        self.assertTrue(window.library.choose('shout'))
        window._to_graph()
        name = window.add('shout', QPointF(700, 300), 'ready')
        take = self.run_it('ship it')
        self.assertEqual(take[name].text, 'SHIP IT.!')

    def test_a_definition_in_the_library_is_shown_read_only(self):
        window = self.window
        window.show_definition('words')
        self.assertEqual(window.buffer.path.name, 'prelude.py')
        self.assertTrue(window.source.isReadOnly())
        self.assertIn('def tidy(', window.source.textCursor().block().text())
        self.assertFalse(window.to_graph.isHidden())
        window._to_graph()
        self.assertEqual(window.source.toPlainText(), self.text())

    def test_new_move_rename_use_and_delete_are_done_to_the_files(self):
        window, files, root = self.window, self.window.files, self.home.root
        made = files.new('graph', 'mine', root)
        self.assertEqual(made, root / 'mine' / 'graph.py')
        self.assertEqual(window.document.path, made)
        self.assertEqual(list(window.canvas.nodes), ['heard', 'pasted'])
        node_file = files.new('node', 'louder', root / 'mine')
        self.assertEqual(window.buffer.path, node_file)
        self.assertIn('louder', window.document.loaded.names)
        window.open(self.mine)
        self.assertNotIn('louder', window.document.loaded.names)   # It is beside another graph.
        files.move_into(node_file, root)                           # One folder up: shared.
        self.assertTrue((root / 'louder.py').is_file())
        window.open(self.mine)
        self.assertIn('louder', window.document.loaded.names)
        window._use()
        self.assertEqual((root / 'in-use').read_text(encoding='utf-8').strip(), 'cleanup')
        self.assertTrue(window.in_use.isChecked())
        moved = files.rename(root / 'cleanup', 'tidy_up')
        self.assertEqual(self.home.in_use, moved / 'graph.py')
        self.assertEqual(window.document.path, moved / 'graph.py')
        files.delete(root / 'mine')
        self.assertFalse((root / 'mine').exists())
        self.assertEqual(len(list((root / '.trash').iterdir())), 1)
        shown = [files.home.shown(item.data(0, Qt.UserRole)) for item in files._items()]
        self.assertIn('post/tidy_up/graph.py', shown)
        self.assertIn('post/louder.py', shown)
        self.assertIn('post/system-prompt.md', shown)
        self.assertNotIn('post/in-use', shown)

    def test_a_shared_prompt_is_a_file_one_folder_up(self):
        window = self.window
        window.open(self.home.root / 'system-prompt.md')
        self.assertEqual(window.buffer.path, self.home.root / 'system-prompt.md')
        self.assertFalse(window.source.isReadOnly())
        window._to_graph()
        self.assertEqual(window.source.asset_names(), ['system-prompt.md'])

    def test_the_post_processor_as_one_file(self):
        window = self.window
        window.show_compiled()
        compiled = window.source.toPlainText()
        self.assertIn('def no_trailing_space(text)', compiled)
        self.assertIn('@graph\ndef cleanup(heard):', compiled)
        self.assertIn("'system-prompt.md':", compiled)
        self.assertTrue(window.source.isReadOnly())


class SourceTests(WindowCase):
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
        said = []
        form.chosen.connect(said.append)
        form.inputs['name'].setCurrentText('openai/gpt-6-luna')
        self.assertEqual(said[-1], 'Model("openai/gpt-6-luna")')   # low is the usual effort, so it is not written.
        form.inputs['thinking'].setChecked(True)
        self.assertEqual(said[-1], 'Model("openai/gpt-6-luna", thinking=True)')

    def test_the_form_opens_on_a_node_and_changes_the_source(self):
        window = self.window
        window.canvas.select_node('cleaned')
        self.assertFalse(window.inspector.model.isHidden())
        window.inspector._open_form()
        window.inspector.form.inputs['effort'].setCurrentText('high')
        window.inspector.form.close()
        self.assertIn('rewrite(Model("anthropic/claude-haiku-5-5", effort="high"), asset("system-prompt.md"))', self.text())
        self.assertEqual(self.on_disk(), self.text())

    def test_names_are_offered_while_typing(self):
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

    def test_the_list_for_adding_finds_names_and_takes_python(self):
        said = []
        palette = Palette(self.window._names(), None, 'words')
        palette.chosen.connect(said.append)
        palette.find.setText('repl')
        self.assertEqual(palette.list.item(0).data(Qt.UserRole), 'replace')
        palette.accept_typed()
        palette = Palette(self.window._names())
        palette.chosen.connect(said.append)
        palette.find.setText('lambda envelope: envelope')
        self.assertEqual(palette.list.count(), 0)
        palette.accept_typed()
        self.assertEqual(said, ['replace', 'lambda envelope: envelope'])
        first = [palette.nodes[i][0] for i in range(3)]
        self.assertEqual(first, ['no_trailing_space', 'tidy', 'strip_fillers'])


if __name__ == '__main__':
    unittest.main()
