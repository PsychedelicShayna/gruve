import unittest

from .envelope import Envelope, Just, Nothing, lift
from .prelude import tidy, upper


class EnvelopeTest(unittest.TestCase):
    def test_just_carries_text_and_named_values(self):
        said = Just('hello', score=0.9)
        self.assertTrue(said)
        self.assertEqual((said.text, said['score'], said.get('missing', 3)), ('hello', 0.9, 3))
        self.assertEqual(repr(said), "Just('hello', score=0.9)")
        with self.assertRaises(TypeError):
            Just(3)

    def test_nothing_is_a_value_with_an_optional_reason(self):
        self.assertFalse(Nothing)
        self.assertFalse(Nothing('too short'))
        self.assertEqual((repr(Nothing), repr(Nothing('too short'))), ('Nothing', "Nothing('too short')"))

    def test_an_envelope_is_changed_by_making_another(self):
        said = Just('a', kept=1)
        other = said.with_('b', more=2)
        self.assertEqual((said.text, said.data), ('a', {'kept': 1}))
        self.assertEqual((other.text, other.data), ('b', {'kept': 1, 'more': 2}))

    def test_map_and_bind_leave_nothing_alone(self):
        self.assertEqual(Just('a').map(str.upper).text, 'A')
        self.assertEqual(Just('a').bind(lambda e: e.with_(e.text * 2)).text, 'aa')
        calls = []
        self.assertFalse(Nothing('no').map(calls.append))
        self.assertFalse(Nothing('no').bind(calls.append))
        self.assertEqual(calls, [])

    def test_the_pipe_on_a_value_runs_the_node_now(self):
        self.assertEqual((Just('  a   b ') | tidy | upper).text, 'A B')
        self.assertEqual(repr(Nothing('quiet') | upper), "Nothing('quiet')")

    def test_what_a_node_returns_becomes_an_envelope(self):
        got = Just('a', kept=1)
        self.assertEqual(lift('b', got), Envelope('b', {'kept': 1}))
        self.assertFalse(lift(None, got))
        self.assertIs(lift(Nothing, got), Nothing)
        with self.assertRaises(TypeError):
            lift(3, got)

    def test_to_names_the_outputs_and_with_forgets_them(self):
        sent = Just('a').to('yes', 'log')
        self.assertEqual(sent.route, ('yes', 'log'))
        self.assertEqual(sent.with_('b').route, ())

    def test_origin_is_the_last_node_of_the_trail(self):
        self.assertEqual(Just('a').origin, 'heard')
        self.assertEqual(Envelope('a', trail=('tidy', 'luna')).origin, 'luna')
