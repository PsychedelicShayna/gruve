from pathlib import Path
import tempfile
import textwrap
import unittest

from ...shape.post.envelope import Just
from ...shape.post.folders import EXAMPLES, GRAPH_FILE, Home
from ...shape.post.running import run
from ...shape.post.world import Rehearsal
from .document import Document, Refused

START = '''
"""Doc."""

def own(text):
    return text + "?"

(
    words := heard | tidy,
    done  := words | paste,
)

# layout: heard=0,0 words=100,0 done=200,0
'''


class DocumentTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Home(Path(folder.name) / 'post')
        (self.home.root / 'mine').mkdir(parents=True)
        self.path = self.home.root / 'mine' / GRAPH_FILE
        self.path.write_text(textwrap.dedent(START).lstrip('\n'))
        self.doc = Document(self.home, self.path)

    def lines(self):
        text = self.path.read_text()
        return [line.strip() for line in text[text.index('(\n'):text.index('\n)')].split('\n')[1:]]

    def test_adding_a_node_writes_one_line_and_saves(self):
        name = self.doc.add('rewrite', (150, 80), 'words')
        self.assertEqual(name, 'rewritten')
        self.assertEqual(self.lines(), ['words     := heard | tidy,', 'done      := words | paste,',
                                        'rewritten := words | rewrite(Model("anthropic/claude-haiku-5-5")),',
                                        'done,'])
        self.assertFalse(self.doc.unsaved)
        self.assertEqual(self.doc.layout['rewritten'], (150, 80))
        self.assertEqual(self.doc.result, 'done')
        self.assertIn('def own(text):', self.path.read_text())

    def test_a_node_added_alone_waits_to_be_wired(self):
        name = self.doc.add('own', (0, 90))
        self.assertEqual((name, self.doc.spec(name).inputs), ('own_1', []))
        self.assertIn('own_1 := unwired | own,', self.lines())
        self.doc.connect('heard', None, name)
        self.assertIn('own_1 := heard | own,', self.lines())

    def test_names_describe_what_leaves_the_node_and_hide_nothing(self):
        self.assertEqual(self.doc.name_for('paste'), 'pasted')
        self.assertEqual(self.doc.name_for('tidy'), 'words_1')
        self.assertEqual(self.doc.name_for('judge("?", ("a", "b"))'), 'kind')
        self.assertEqual(self.doc.name_for('own'), 'own_1')

    def test_edges_are_connected_and_taken_away(self):
        loud = self.doc.add('upper', (0, 0), 'heard')
        self.doc.connect(loud, None, 'done')
        self.assertIn('done  := each(words, loud) | paste,', self.lines())
        self.doc.set_gate('done', 'race')
        self.assertIn('done  := race(words, loud) | paste,', self.lines())
        self.doc.disconnect('words', None, 'done')
        self.assertIn('done  := loud | paste,', self.lines())
        self.assertEqual(self.doc.spec('done').gate, 'each')

    def test_changes_the_graph_cannot_take_are_refused_and_change_nothing(self):
        before = self.path.read_text()
        for change, reason in [
            (lambda: self.doc.connect('done', None, 'words'), 'cannot lead back'),
            (lambda: self.doc.connect('words', None, 'done'), 'already there'),
            (lambda: self.doc.connect('words', None, 'heard'), 'Nothing can lead into heard'),
            (lambda: self.doc.connect('words', 'yes', 'done'), "no output named 'yes'"),
            (lambda: self.doc.set_node_text('words', 'tidy('), 'not Python'),
            (lambda: self.doc.set_node_text('words', 'nowhere'), "name 'nowhere' is not defined"),
            (lambda: self.doc.set_node_text('words', '"text"'), 'is not a node'),
            (lambda: self.doc.rename('words', 'done'), 'already a node called done'),
            (lambda: self.doc.rename('words', 'paste'), 'already the name of a node'),
            (lambda: self.doc.rename('words', 'two words'), 'cannot be a name'),
            (lambda: self.doc.set_gate('done', 'sometimes'), 'not a gate'),
            (lambda: self.doc.remove(['gone']) or self.doc.spec('gone'), 'no node called gone'),
        ]:
            with self.subTest(reason), self.assertRaisesRegex(Refused, reason):
                change()
            self.assertEqual(self.path.read_text(), before)

    def test_renaming_follows_every_edge_the_result_and_the_layout(self):
        self.doc.rename('words', 'said')
        self.assertEqual(self.lines(), ['said := heard | tidy,', 'done := said | paste,'])
        self.assertEqual(self.doc.layout['said'], (100, 0))
        self.doc.rename('done', 'end')
        self.assertEqual(self.doc.result, 'end')

    def test_removing_a_node_removes_its_edges(self):
        self.doc.remove(['words'])
        self.assertEqual(self.lines(), ['done := unwired | paste,'])
        self.assertNotIn('words', self.doc.layout)
        self.doc.remove(['done', 'heard'])
        self.assertEqual(self.lines(), ['heard,'])
        self.assertIsNone(self.doc.result)

    def test_nothing_is_changed_while_the_source_has_a_mistake(self):
        """Only the nodes before the mistake are read then. Writing those back would lose the rest."""
        broken = self.doc.text.replace('| paste', '| pastee')
        self.doc.set_text(broken)
        self.assertTrue(self.doc.problems)
        for change in (lambda: self.doc.add('upper', (0, 0), 'words'), lambda: self.doc.remove(['words']),
                       lambda: self.doc.set_gate('words', 'queue'), lambda: self.doc.rename('words', 'other')):
            with self.assertRaisesRegex(Refused, 'Put the source right first'):
                change()
        self.assertEqual(self.doc.text, broken)
        self.doc.move({'words': (300, 300)})   # A place is only a comment, so that is still kept.
        self.assertIn('pastee', self.doc.text)
        self.assertIn('words=300,300', self.doc.text)

    def test_a_gate_goes_when_one_edge_is_left(self):
        other = self.doc.add('upper', (300, 300), 'heard')
        self.doc.connect(other, None, 'done')
        self.doc.set_gate('done', 'race')
        self.assertIn(f'done  := race(words, {other}) | paste,', self.lines())
        self.doc.remove([other])
        self.assertEqual(self.lines()[-1], 'done  := words | paste,')

    def test_the_node_text_can_be_changed_and_its_outputs_follow(self):
        self.doc.set_node_text('words', 'judge("Which?", ("a", "b"))')
        self.assertEqual(self.doc.outputs('words'), ('a', 'b'))
        self.doc.disconnect('words', None, 'done')
        self.doc.connect('words', 'b', 'done')
        self.assertIn('done  := words.b | paste,', self.lines())
        with self.assertRaisesRegex(Refused, "no output named 'b'"):
            self.doc.set_node_text('words', 'judge("Which?", ("a", "c"))')

    def test_the_result_is_written_last(self):
        self.doc.set_result('words')
        self.assertEqual(self.lines()[-1], 'words,')
        self.assertEqual(run(self.doc.graph, Just(' a '), Rehearsal(speed=0)).result.trail, ('words',))

    def test_moving_changes_only_the_layout_line(self):
        before = self.path.read_text().split('\n')
        self.doc.move({'words': (120.4, -30), 'done': (200, 0)})
        after = self.path.read_text().split('\n')
        self.assertEqual(after[:-2], before[:-2])
        self.assertEqual(after[-2], '# layout: heard=0,0 words=120,-30 done=200,0')

    def test_typed_text_is_not_saved_until_asked_and_canvas_changes_then_wait_too(self):
        typed = self.doc.text.replace('heard | tidy', 'heard | upper')
        self.doc.set_text(typed)
        self.assertTrue(self.doc.unsaved)
        self.assertEqual(self.doc.spec('words').text, 'upper')
        self.doc.add('paste', (0, 0), 'heard')
        self.assertTrue(self.doc.unsaved)
        self.assertIn('heard | tidy', self.path.read_text())
        self.doc.save()
        self.assertIn('pasted := heard | paste,', self.lines())

    def test_text_with_a_mistake_is_kept_and_the_canvas_waits(self):
        self.doc.set_text(self.doc.text.replace('heard | tidy', 'heard | nowhere'))
        self.assertIn("'nowhere' is not defined", self.doc.problems[0].message)
        self.doc.set_text('(')
        self.assertIsNone(self.doc.graph)
        with self.assertRaisesRegex(Refused, 'Fix the source first'):
            self.doc.add('paste', (0, 0))

    def test_undo_and_redo_restore_the_text_and_the_file(self):
        first = self.path.read_text()
        self.doc.add('upper', (0, 0), 'heard')
        second = self.path.read_text()
        self.assertTrue(self.doc.undo())
        self.assertEqual(self.path.read_text(), first)
        self.assertTrue(self.doc.redo())
        self.assertEqual(self.path.read_text(), second)
        self.assertFalse(self.doc.redo())

    def test_an_example_cannot_be_changed(self):
        doc = Document(self.home, EXAMPLES / 'fastest' / GRAPH_FILE)
        before = doc.path.read_text()
        with self.assertRaisesRegex(Refused, 'Duplicate it'):
            doc.add('paste', (0, 0))
        doc.move({'words': (1, 1)})
        self.assertEqual(doc.layout['words'], (1, 1))
        self.assertEqual(doc.path.read_text(), before)

    def test_a_graph_wired_by_other_code_keeps_its_source_when_nodes_move(self):
        self.path.write_text('last = heard | tidy\n(last | paste,)\n')
        doc = Document(self.home, self.path)
        with self.assertRaisesRegex(Refused, 'cannot rewrite'):
            doc.add('upper', (0, 0))
        doc.move({'last': (5, 6)})
        self.assertEqual(self.path.read_text(), 'last = heard | tidy\n(last | paste,)\n\n# layout: last=5,6\n')
