"""Building a graph with the mouse and with keys, and what that writes into the file."""
import ast
import unittest
from unittest.mock import patch

from .testing import SOURCE, WindowCase  # First, because it skips these tests where there is no Qt.
from PySide6.QtCore import QMimeData, QPoint, QPointF, Qt
from PySide6.QtGui import QDropEvent
from PySide6.QtTest import QTest
from PySide6.QtWidgets import QApplication, QMenu

from ...shape.nodes.shelf import LIBRARY
from ...shape.nodes.tuples import CannotDraw, End
from ..editor.drive import wait
from .cards import AddCard, NameCard, RuleCard, ValueCard


PLAIN = SOURCE.replace('        tidy := unstumble(said),\n        paste(tidy),', '        said,')


class CanvasTests(WindowCase):
    def test_a_wire_is_drawn_from_ring_to_ring(self):
        self.canvas.add(self.window.shelf.library['copy'], (900, 200))
        copy = next(part.id for part in self.canvas.drawing.parts if part.calls == 'copy')
        self.drag(self.at('tidy', 'out'), self.at(copy, 'in', 'said'))
        self.assertIn('copy(tidy)', ' '.join(self.body))
        self.assertIn((End('tidy'), copy, 'said'), [wire.key for wire in self.canvas.wires])

    def test_the_view_holds_still_for_the_mouse(self):
        self.canvas.fit()
        self.canvas._glide_to(QPointF(900, 900), .5)
        self.click(self.at('tidy'))
        before = self.canvas.mapToScene(QPoint(0, 0))
        QTest.qWait(80)
        self.assertEqual(self.canvas.mapToScene(QPoint(0, 0)), before)

    def test_a_wire_that_is_let_go_offers_nodes_and_goes_into_the_one_that_is_chosen(self):
        self.drag(self.at('tidy', 'out'), self.find_empty())
        card = self.canvas.card
        self.assertIsInstance(card, AddCard)
        QTest.keyClicks(card.search, 'clipbo')  # It also looks at what a node does.
        self.press(Qt.Key_Return, on=card.search)
        self.assertEqual(self.body, ['tidy := unstumble(said),', 'paste(tidy),', 'copy(tidy),'])

    def test_a_second_wire_asks_what_happens_where_they_meet(self):
        paste = next(part.id for part in self.canvas.drawing.parts if part.calls == 'paste')
        self.drag(self.at('said', 'out'), self.at(paste, 'in', 'said', End('tidy')))
        self.assertIn('paste(first(tidy, said)),', self.body)
        card = self.canvas.card
        self.assertIsInstance(card, RuleCard)
        QTest.keyClicks(card.rows, '3')
        QApplication.processEvents()
        self.assertIn('paste(every(tidy, said)),', self.body)

    def test_a_node_goes_into_a_wire(self):
        self.canvas.document.replace(self.text.replace('paste(tidy)', 'paste(prefer(tidy, said))'))
        wire = next(wire for wire in self.canvas.wires if wire.end == End('tidy'))
        self.click(self.canvas.mapFromScene(wire.path.pointAtPercent(0.5)))
        self.canvas.close_card()
        self.assertIs(self.canvas.picked_wire, wire)
        self.press(Qt.Key_A)
        QTest.keyClicks(self.canvas.card.search, 'trim')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertEqual(self.body[-2:], ['trimmed := trim(tidy),', 'paste(prefer(trimmed, said)),'])

    def test_an_import_that_did_not_work_out_leaves_nothing_behind(self):
        names = self.window.shelf._known(self.home / 'words/names.py')
        with patch.object(self.canvas, 'apply', side_effect=CannotDraw('No')):
            self.canvas.add(names['fix'], (0, 0))
        self.assertEqual(self.window.shelf.text(self.home / 'main.py'), SOURCE)

    def test_a_wire_is_pulled_off_and_put_elsewhere(self):
        paste = next(part.id for part in self.canvas.drawing.parts if part.calls == 'paste')
        self.drag(self.at(paste, 'in', 'said', End('tidy')), self.find_empty())
        self.assertEqual(self.body, ['tidy := unstumble(said),', 'paste(),'])
        self.press(Qt.Key_Z, Qt.ControlModifier)
        self.assertEqual(self.text, SOURCE)

    def test_the_end_takes_a_second_wire_like_any_other_place(self):
        self.drag(self.at('tidy', 'out'), self.at('', 'in'))
        self.assertEqual(self.body[-1], 'tidy,')
        self.drag(self.at('said', 'out'), self.at('', 'in'))
        self.assertEqual(self.body[-1], 'first(tidy, said),')
        card = self.canvas.card
        self.assertIsInstance(card, RuleCard)
        self.press(Qt.Key_0, on=card.rows)  # The new one instead of the old one.
        self.assertEqual(self.body[-1], 'said,')
        self.drag(self.at('tidy', 'out'), self.at('', 'in'))
        self.canvas.card._choose('apart')
        self.assertIn('Out(said=said, tidy=tidy),', self.body)
        self.assertEqual(
            self.window.shelf.true_face(self.window.shelf._known(self.home / 'main.py')['main']).outputs,
            ('said', 'tidy'),
        )

    def test_a_node_that_is_added_is_in_the_flow_at_once(self):
        self.canvas.document.replace(PLAIN)
        self.press(Qt.Key_A)
        QTest.keyClicks(self.canvas.card.search, 'trim')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertEqual(self.body, ['trimmed := trim(said),'])
        self.press(Qt.Key_A)  # After the selected one, which leads to the end.
        QTest.keyClicks(self.canvas.card.search, 'around')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertEqual(self.body, ['trimmed := trim(said),', 'framed := around(trimmed),'])
        self.press(Qt.Key_A)
        QTest.keyClicks(self.canvas.card.search, 'append')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertEqual(self.body[-2:], ['append(framed),', 'framed,'])  # Nothing comes out of it. It is a branch.
        boxes = [piece.mapRectToScene(piece.rect()) for piece in self.canvas.pieces.values()]
        self.assertFalse(any(one.intersects(other) for one in boxes for other in boxes if one is not other))
        self.canvas.pick({'framed'})  # What only branches off is not where the words go.
        self.canvas.add(self.window.shelf.library['trim'], *self.canvas.find_spot())
        self.assertEqual(self.body[-2:], ['append(framed),', 'trimmed_2 := trim(framed),'])

    def test_a_wire_makes_way_for_a_node_with_its_name(self):
        self.canvas.document.replace(PLAIN.replace('        said,', '        trim := unstumble(said),\n        trim,'))
        self.canvas.pick({'trim'})
        self.canvas.add(self.window.shelf.library['trim'], *self.canvas.find_spot())
        self.assertEqual(self.body, ['trim_1 := unstumble(said),', 'trimmed := trim(trim_1),'])
        self.run_it('um it works')
        self.assertEqual(self.bench.last['words'], 'It works.')

    def test_the_right_button_offers_what_can_be_done_there(self):
        def find(menu, *names):
            for name in names[:-1]:
                menu = next(item for item in menu.findChildren(QMenu) if item.title() == name)
            return next(action for action in menu.actions() if action.text().startswith(names[-1]))

        def open_menu(at):
            QTest.mouseClick(self.canvas.viewport(), Qt.RightButton, Qt.NoModifier, at)
            QApplication.processEvents()
            menu = QApplication.activePopupWidget()
            self.addCleanup(menu.close)
            return menu

        self.canvas.document.replace(PLAIN)
        find(open_menu(self.find_empty()), 'Words', 'swap').trigger()
        self.assertEqual(self.body, ['swapped := swap(said),'])
        QApplication.activePopupWidget().close()
        self.canvas.fit(at_once=True)
        self.assertEqual(find(open_menu(self.at('swapped')), 'words').text(), 'words: “cash: cache, jason: JSON”')
        QApplication.activePopupWidget().close()
        wire = next(wire for wire in self.canvas.wires if not wire.to.id)
        middle = self.canvas.mapFromScene(wire.path.pointAtPercent(.5))
        find(open_menu(middle), 'Put a node into it', 'Words', 'trim').trigger()
        self.assertEqual(self.body, ['swapped := swap(said),', 'trimmed := trim(swapped),'])
        QApplication.activePopupWidget().close()
        self.canvas.fit(at_once=True)
        find(open_menu(self.at('swapped')), 'Remove').trigger()
        self.assertEqual(self.body, ['trimmed := trim(said),'])

    def test_everything_works_with_keys(self):
        self.canvas.setFocus()
        self.canvas.pick({'said'})
        self.press(Qt.Key_Right)
        self.assertEqual(self.canvas.selection, {'tidy'})
        self.press(Qt.Key_A)
        QTest.keyClicks(self.canvas.card.search, 'trim')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertIn('trimmed := trim(tidy),', self.body)
        self.assertEqual(self.canvas.selection, {'trimmed'})
        self.press(Qt.Key_F2)
        card = self.canvas.card
        self.assertIsInstance(card, NameCard)
        card.field.setText('short')
        self.press(Qt.Key_Return, on=card.field)
        self.assertIn('short := trim(tidy),', self.body)
        self.press(Qt.Key_Delete)
        self.assertEqual(self.text, SOURCE)

    def test_wires_and_values_need_no_mouse(self):
        self.canvas.document.replace(SOURCE.replace('paste', 'append'))
        self.canvas.pick({'said'})
        self.press(Qt.Key_W)
        QTest.keyClicks(self.canvas.card.search, 'append')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.assertIn('append(first(tidy, said)),', self.body)
        self.press(Qt.Key_Escape, on=self.canvas.card)
        paste = next(part.id for part in self.canvas.drawing.parts if part.calls == 'append')
        self.canvas.pick({paste})
        self.press(Qt.Key_M)
        self.assertIsInstance(self.canvas.card, RuleCard)
        self.press(Qt.Key_2, on=self.canvas.card.rows)
        self.canvas.pick({paste})
        self.press(Qt.Key_V)
        self.assertIsInstance(self.canvas.card, ValueCard)
        self.canvas.card.field.setPlainText('log.md')
        self.press(Qt.Key_Return, on=self.canvas.card.field)
        self.assertIn("append(prefer(tidy, said), file='log.md'),", self.body)

    def test_a_wire_is_not_offered_where_it_would_lead_back_into_itself(self):
        self.canvas.add(self.window.shelf.library['trim'], (900, 200), after=End('tidy'))
        added = next(part.id for part in self.canvas.drawing.parts if part.calls == 'trim')
        self.canvas.pick({added})
        self.press(Qt.Key_W)
        self.assertEqual([name for name, *_ in self.canvas.card.items], ['paste', 'Your window'])

    def test_a_name_that_cannot_be_used_is_explained_and_changes_nothing(self):
        heard = []
        self.canvas.said.connect(lambda text, is_problem: heard.append((text, is_problem)))
        self.canvas.rename('tidy', 'paste')
        self.assertEqual(self.text, SOURCE)
        self.assertTrue(heard[0][1])

    def test_a_removed_node_leaves_its_wire_whole(self):
        self.canvas.pick({'tidy'})
        self.press(Qt.Key_Delete)
        self.assertEqual(self.body, ['paste(said),'])

    def test_a_value_is_changed_where_it_stands(self):
        self.canvas.document.replace(SOURCE.replace('paste', 'append'))
        self.canvas.open_value(next(part.id for part in self.canvas.drawing.parts if part.calls == 'append'), 'file')
        card = self.canvas.card
        self.assertIsInstance(card, ValueCard)
        card.field.setPlainText('log.md')
        self.press(Qt.Key_Return, on=card.field)
        self.assertIn("append(tidy, file='log.md'),", self.body)

    def test_nodes_become_one_that_opens_and_closes(self):
        self.canvas.pick({'said'})
        self.press(Qt.Key_A)
        QTest.keyClicks(self.canvas.card.search, 'swap')
        self.press(Qt.Key_Return, on=self.canvas.card.search)
        self.canvas.connect_wire(End('swapped'), 'tidy', 'said')
        self.canvas.close_card()
        self.canvas.set_rule('tidy', 'said', 'prefer')
        self.canvas.pick({'swapped', 'tidy'})
        self.press(Qt.Key_G, Qt.ControlModifier)
        self.canvas.card.field.setText('last polish.')  # As it comes from dictation.
        self.press(Qt.Key_Return, on=self.canvas.card.field)
        QTest.qWait(300)
        self.assertEqual(self.canvas.name, 'main')  # That Enter was for the card, and not for the canvas.
        self.assertIn('def last_polish(said):', self.text)
        made = next(part for part in self.canvas.drawing.parts if part.calls == 'last_polish')
        self.click(self.at(made.id), twice=True)
        wait(lambda: self.canvas.name == 'last_polish', what='diving in')
        self.assertEqual([level.name for level in self.window.levels], ['main', 'last_polish'])
        self.canvas.pick(set())
        self.press(Qt.Key_Escape)
        self.assertEqual(self.canvas.name, 'main')
        self.assertEqual(self.canvas.selection, {made.id})

    def test_a_new_node_is_made_where_it_is_needed(self):
        self.drag(self.at('tidy', 'out'), self.find_empty())
        card = self.canvas.card
        QTest.keyClicks(card.search, 'shout loud')
        self.press(Qt.Key_Return, on=card.search)
        self.assertIn('def shout_loud(said: str):', self.text)
        self.assertIn('loud := shout_loud(tidy),', self.body)
        ast.parse(self.text)
        source = self.window.source  # It wants to be written now.
        wait(lambda: 'def shout_loud' in source.editor.text() and source.cursor[0] == self.text.split('\n').index(
            '    return said'), what='the cursor in its body')

    def test_a_name_that_code_cannot_have_leaves_nothing_behind(self):
        for name in 'class', 'trim', '2nd':
            self.canvas.make_node(name, True, *self.canvas.find_spot())
            self.assertEqual((self.text, self.window.shelf.drafts), (SOURCE, {}), name)
        self.run_it('um hello')
        self.assertEqual(self.bench.last['words'], 'Hello.')

    def test_places_are_kept_with_the_file(self):
        before = self.canvas.pieces['tidy'].pos()
        self.drag(self.at('tidy'), self.at('tidy') + QPoint(0, 90))
        after = self.canvas.pieces['tidy'].pos()
        self.assertGreater(after.y(), before.y())
        self.assertFalse(self.canvas.document.is_changed)
        self.assertEqual(self.window.shelf.recall('positions')['main.py:main']['tidy'], [after.x(), after.y()])
        self.window.documents.clear()
        self.window.open(self.home / 'main.py')
        self.assertEqual(self.canvas.pieces['tidy'].pos(), after)
        self.press(Qt.Key_Z, Qt.ControlModifier)  # Nothing before that. It must not fail.

    def test_a_node_and_a_text_are_dropped_from_the_folder(self):
        def drop(kind, value, point):
            mime = QMimeData()
            mime.setData(kind, value)
            self.canvas.dropEvent(QDropEvent(QPointF(point), Qt.CopyAction, mime, Qt.LeftButton, Qt.NoModifier))

        drop('application/x-gruve-node', b'mine.words.names:fix', self.find_empty())
        self.assertIn('from mine.words.names import fix', self.text)
        self.assertIn('fix()', ' '.join(self.body))  # This graph has no wire to its end that it could go into.
        drop('application/x-gruve-node', b'gruve:ask', QPoint(300, 60))
        ask = next(part.id for part in self.canvas.drawing.parts if part.calls == 'ask')
        drop('application/x-gruve-text', b'prompts/short.md', self.at(ask))
        self.assertIn("rules=Text('prompts/short.md')", ' '.join(self.body))

    def test_the_library_is_only_shown(self):
        self.window.open(LIBRARY / 'examples/second_opinion.py')
        text = self.text
        self.canvas.pick({'chosen'})
        self.press(Qt.Key_Delete)
        self.press(Qt.Key_A)
        self.assertIsNone(self.canvas.card)
        self.assertEqual(self.text, text)


if __name__ == '__main__':
    unittest.main()
