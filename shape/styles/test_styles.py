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

    def iter_lines(self):
        return [line.encode() for line in ('event: message', '', *self.lines, 'data: [DONE]')]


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
            xai.read_stream([f'data: {json.dumps(delta("Delete the"))}'.encode()])

    def test_loses_no_part_of_an_answer(self):
        def read(*lines):
            return xai.read_stream(line.encode() for line in lines)[0]

        do, never = json.dumps(delta('Do ')), json.dumps(delta('never '))
        rest = [f'data: {json.dumps(delta("delete it."))}', '', 'data: [DONE]']
        self.assertEqual(read(f'data: {do}', '', f'data:{never}', '', *rest), 'Do never delete it.')
        for broken in never[:-4], '7', '{"type": "response.output_text.delta"}', '{"type": "response.output_text.delta", "delta": 7}':
            with self.subTest(broken), self.assertRaisesRegex(RuntimeError, 'cannot be read'):
                read(f'data: {do}', '', f'data: {broken}', '', *rest)
        output = [{'type': 'reasoning', 'content': [{'type': 'reasoning_text', 'text': 'Hm.'}]},
                  {'type': 'message', 'content': [{'type': 'output_text', 'text': 'Do never delete it.'}]}]
        self.assertEqual(read(f'data: {do}', '', 'event:response.completed',
                              f'data: {json.dumps({"response": {"output": output}})}', ''), 'Do never delete it.')

    def test_refuses_an_answer_with_a_part_that_has_no_text(self):
        blocks = [{'type': 'output_text', 'text': text} for text in ('Do ', None, 'delete it.')]
        end = {'type': 'response.completed', 'response': {'output': [{'type': 'message', 'content': blocks}]}}
        with self.assertRaisesRegex(RuntimeError, 'has no text'):
            xai.read_stream(f'data: {json.dumps(event)}'.encode() for event in (delta('Do never delete it.'), end))

    def test_knows_the_end_of_an_answer(self):
        def read(*events):
            def lines():
                for event in events:
                    yield f'data: {json.dumps(event)}'.encode()
                raise OSError('read on after the end')
            return xai.read_stream(lines())

        for kind in 'response.completed', 'response.done':
            self.assertEqual(read(delta('Hello.'), {'type': kind, 'response': {'id': 'r', 'status': 'completed'}}), ('Hello.', 'r'))
        for event in ({'type': 'response.completed', 'response': {'status': 'incomplete'}}, {'error': {'message': 'overloaded'}}):
            with self.subTest(event), self.assertRaises(RuntimeError):
                read(delta('Delete the'), event)
        with self.assertRaisesRegex(RuntimeError, 'overloaded'):
            xai.read_stream(line.encode() for line in (
                f'data: {json.dumps(delta("Delete the"))}', '', 'event: message', 'data: {"error": {"message": "overloaded"}}', '', 'data: [DONE]'))

    def test_an_answer_may_contain_a_line_separator(self):
        answer = xai.requests.Response()
        answer.status_code = 200
        line = json.dumps(delta('one\u2028two'), ensure_ascii=False)
        answer.raw = io.BytesIO(f'data: {line}\n\ndata: [DONE]\n\n'.encode())
        with patch.dict(os.environ, XAI_API_KEY='key'), patch.object(xai.requests, 'post', return_value=answer):
            self.assertEqual(xai.respond({}, 1)[0], 'one\u2028two')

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
