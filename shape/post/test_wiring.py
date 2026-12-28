import unittest

from .envelope import Just
from .prelude import Model, judge, paste, replace, rewrite, tidy, upper
from .wiring import Board, NotANode, as_node, each, graph, graph_from, node, outputs, race
from .naming import name_from_source


def shout(text, times=1):
    return text.upper() * times


def whole(envelope):
    return envelope


class NodeTest(unittest.TestCase):
    def test_a_text_parameter_gets_text_and_any_other_gets_the_envelope(self):
        self.assertTrue(as_node(shout).takes_text)
        self.assertFalse(as_node(whole).takes_text)
        self.assertEqual(as_node(lambda value: value.with_(value.text + '!'))(Just('a')).text, 'a!')

    def test_calling_with_arguments_gives_a_new_node(self):
        twice = as_node(shout)(times=2)
        self.assertEqual(twice(Just('a')).text, 'AA')
        self.assertEqual(as_node(shout)(Just('a')).text, 'A')
        self.assertEqual(replace('a', 'b')(Just('banana')).text, 'bbnbnb')
        self.assertEqual(repr(replace('a', 'b')), "replace('a', 'b')")

    def test_the_outputs_of_judge_are_its_answers(self):
        self.assertEqual(judge('Which?', ('yes', 'no')).outputs, ('yes', 'no'))
        self.assertEqual(judge.outputs, ())

        @outputs('left', 'right')
        def split(envelope):
            return envelope.to('left')
        self.assertEqual((split.outputs, split.shape), (('left', 'right'), 'envelope → left | right'))

    def test_what_is_not_callable_is_not_a_node(self):
        board = Board()
        with self.assertRaises(NotANode):
            board.heard | 'paste'
        with self.assertRaises(NotANode):
            board.heard | board.heard


class TracingTest(unittest.TestCase):
    def test_the_pipe_on_an_edge_places_a_node_and_gives_the_edge_leaving_it(self):
        board = Board()
        words = board.heard | tidy
        loud = upper(words)
        both = (words, loud) | paste
        self.assertEqual([p.node.name for p in board.placed], ['tidy', 'upper', 'paste'])
        self.assertEqual(board.placed[0].inputs, (board.heard,))
        self.assertEqual([edge.placed for edge in both.placed.inputs], [words.placed, loud.placed])
        self.assertEqual(both.placed.gate, 'each')

    def test_a_gate_is_written_around_the_edges_that_meet(self):
        board = Board()
        a, b = board.heard | tidy, board.heard | upper
        self.assertEqual((race(a, b) | paste).placed.gate, 'race')
        self.assertEqual((each([a, b]) | paste).placed.gate, 'each')
        with self.assertRaises(TypeError):
            race('a')

    def test_a_named_output_is_an_attribute_of_the_edge(self):
        board = Board()
        kind = board.heard | judge('Which?', ('prose', 'note'))
        self.assertEqual((kind.note | paste).placed.inputs[0].output, 'note')
        with self.assertRaisesRegex(AttributeError, 'has no output named .command.. It has: prose, note'):
            kind.command

    def test_an_unwired_node_has_no_inputs(self):
        board = Board()
        self.assertEqual((board.unwired | tidy).placed.inputs, ())

    def test_names_and_text_are_read_from_the_source(self):
        @graph
        def made(heard):
            return (
                words := heard | tidy,
                quick := words | rewrite(Model("openai/gpt-6-luna"), prompt="Fix it."),
                words | replace("a", "b") | upper,
                paste(quick),
            )
        self.assertEqual([(p.name, p.text) for p in made.placed], [
            ('words', 'tidy'), ('quick', 'rewrite(Model("openai/gpt-6-luna"), prompt="Fix it.")'),
            ('replace', 'replace("a", "b")'), ('upper', 'upper'), ('paste', 'paste')])
        self.assertIs(made.result, made.placed[-1])

    def test_names_that_clash_are_made_different(self):
        board = Board()
        first, second = board.heard | tidy, board.heard | tidy
        first.placed.name = second.placed.name = 'same'
        made = graph_from(board, 'made', second)
        self.assertEqual([p.name for p in made.placed], ['same', 'tidy'])
        named = graph_from(board, 'made', second, in_scope={'tidy'})
        self.assertEqual([p.name for p in named.placed], ['same', 'tidy'])

    def test_text_not_on_disk_can_be_given(self):
        board = Board()
        code = compile('x = heard | tidy', '<open in the editor>', 'exec')
        exec(code, {'heard': board.heard, 'tidy': tidy})
        name_from_source(board.placed, {'<open in the editor>': 'x = heard | tidy'})
        self.assertEqual((board.placed[0].name, board.placed[0].text), ('x', 'tidy'))

    def test_node_marks_a_function_without_changing_one_that_is_marked(self):
        made = node(shout)
        self.assertIs(node(made), made)
        self.assertEqual(node(kind='effect')(shout).kind, 'effect')
