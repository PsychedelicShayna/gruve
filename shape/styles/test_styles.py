"""Rewriting in a style, with a stand-in for xAI."""
import io
import json
import os
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

from . import rewrite as styles, xai


class Answer:
    ok = True

    def __init__(self, *events):
        self.lines = [f'data: {json.dumps(event)}' for event in events]

    def iter_lines(self, decode_unicode):
        return ['event: message', '', *self.lines, 'data: [DONE]']


def delta(text):
    return {'type': 'response.output_text.delta', 'delta': text}


class StyleTests(unittest.TestCase):
    def rewrite(self, *events, arguments=()):
        """What is printed for "hello", and the request that was sent."""
        said = io.StringIO()
        with patch.dict(os.environ, XAI_API_KEY='key'), redirect_stdout(said), \
                patch('sys.argv', ['styles', '--text', 'hello', *arguments]), \
                patch.object(xai.requests, 'post', return_value=Answer(*events)) as post:
            styles.main()
        return said.getvalue(), post.call_args

    def test_asks_for_the_chosen_style_and_prints_the_answer(self):
        said, call = self.rewrite(delta('*wa'), delta('ves*'), arguments=['--style', 'narikiri', '--profile', 'grok'])
        self.assertEqual(said, '*waves*\n')
        self.assertEqual(call.args, ('https://api.x.ai/v1/responses',))
        self.assertEqual(call.kwargs['headers']['Authorization'], 'Bearer key')
        body = call.kwargs['json']
        self.assertEqual((body['model'], body['store'], body['input'][0]['content']), ('grok-4.3', False, 'hello'))
        self.assertIn('roleplay prose', body['instructions'])

    def test_reads_an_answer_that_comes_in_one_piece_or_fails(self):
        whole = {'type': 'response.completed', 'response': {'id': 'r', 'output': [{'content': [{'text': 'Hello.'}]}]}}
        self.assertEqual(self.rewrite(whole)[0], 'Hello.\n')
        with self.assertRaisesRegex(RuntimeError, 'too long'):
            self.rewrite({'type': 'error', 'message': 'too long'})

    def test_delivers_no_part_of_an_answer(self):
        with self.assertRaisesRegex(RuntimeError, 'max_output_tokens'):
            self.rewrite(delta('Delete the'), {'type': 'response.incomplete', 'response': {'incomplete_details': {'reason': 'max_output_tokens'}}})
        with self.assertRaisesRegex(RuntimeError, 'connection ended'):
            xai.read_stream([f'data: {json.dumps(delta("Delete the"))}'])

    def test_uses_our_own_sign_in_without_a_key(self):
        with patch.dict(os.environ), patch.object(xai, 'access_token', return_value='own'):
            os.environ.pop('XAI_API_KEY', None)
            os.environ.pop('GROK_API_KEY', None)
            self.assertEqual(xai.bearer(), 'own')

    def test_names_what_there_is_when_a_style_is_unknown(self):
        with self.assertRaisesRegex(ValueError, 'narikiri'):
            self.rewrite(arguments=['--style', 'nope'])


if __name__ == '__main__':
    unittest.main()
