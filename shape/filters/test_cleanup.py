"""Direct cleanup tests use made-up responses, a fake connection and no provider keys."""
import io
import json
from pathlib import Path
import runpy
import unittest
from unittest.mock import Mock, patch

from . import cleanup

EXAMPLES = Path(__file__).parent / 'examples/presets'


def response(*events):
    return b''.join(b'event: update\r\ndata: ' + json.dumps(e).encode() + b'\r\n\r\n' for e in events)


def delta(text):
    return {'type': 'response.output_text.delta', 'delta': text}


def completed(text, **more):
    return {'type': 'response.completed', 'response': {
        'status': 'completed', 'output': [{'type': 'message', 'content': [
            {'type': 'output_text', 'text': text}]}], **more}}


class CleanupTest(unittest.TestCase):
    def setUp(self):
        self.key = self.enterContext(patch.object(cleanup, 'load_key', return_value='invented-key'))
        self.connect = self.enterContext(patch.object(cleanup, '_connection'))
        self.connection = self.connect.return_value

    def reply(self, data, status=200):
        stream = io.BytesIO(data)
        stream.status = status
        self.connection.getresponse.return_value = stream

    def example(self, name='luna', text=' Tuesday or rather Thursday. '):
        module = runpy.run_path(str(EXAMPLES / f'cleanup-{name}/10-cleanup.py'))
        return module['transform'](text)

    def test_luna_goes_direct_and_stops_at_the_completed_event(self):
        answer = '<transcript>  Thursday.  </transcript>'
        self.reply(response(delta(answer[:5]), delta(answer[5:]), completed(answer)) + b'data: malformed\n\n')
        self.assertEqual(self.example(), 'Thursday.')
        self.key.assert_called_once_with('openai')
        self.connect.assert_called_once_with('api.openai.com')
        method, route, data, headers = self.connection.request.call_args.args
        self.assertEqual((method, route), ('POST', '/v1/responses'))
        self.assertEqual(headers['Authorization'], 'Bearer invented-key')
        body = json.loads(data)
        self.assertEqual(body['model'], 'gpt-6-luna')
        self.assertEqual(body['service_tier'], 'priority')
        self.assertEqual(body['reasoning'], {'effort': 'low'})
        self.assertTrue(body['stream'])
        self.assertFalse(body['store'])
        self.assertNotIn('invented-key', str(body))
        self.assertEqual(body['input'][0]['content'][0]['text'],
                         '<transcript>\nTuesday or rather Thursday.\n</transcript>')
        self.connection.close.assert_called_once()

    def test_haiku_keeps_its_settings_and_requirements(self):
        self.reply(json.dumps({'stop_reason': 'end_turn', 'content': [
            {'type': 'thinking', 'thinking': 'private'}, {'type': 'text', 'text': 'Hello 🌍'}]}).encode())
        with patch.dict('os.environ', CLEANUP_THINKING='disabled', CLEANUP_EFFORT='low'):
            self.assertEqual(self.example('haiku'), 'Hello 🌍')
        self.key.assert_called_once_with('anthropic')
        self.connect.assert_called_once_with('api.anthropic.com')
        method, route, data, headers = self.connection.request.call_args.args
        self.assertEqual((method, route), ('POST', '/v1/messages'))
        self.assertEqual(headers['x-api-key'], 'invented-key')
        body = json.loads(data)
        self.assertEqual(body['model'], 'claude-haiku-5-5')
        self.assertEqual(body['thinking'], {'type': 'disabled'})
        self.assertEqual(body['output_config'], {'effort': 'low'})
        self.assertEqual(body['max_tokens'], 16000)
        self.assertNotIn('invented-key', str(body))

    def test_failed_truncated_refused_malformed_or_inconsistent_stream_is_not_pasted(self):
        for frame in (b'', b'data: [DONE]\n\n', b'data: {\n\n',
                      response(delta('clipped')), response(delta('clipped'), completed('whole')),
                      response(delta('no'), completed('no', status='incomplete')),
                      response(delta('no'), completed('no', error={'message': 'invented-key'})),
                      response(delta('no'), {'type': 'response.refusal.done'}, completed('no')),
                      response({'type': 'error'}, completed('')), response(delta(' '), completed(' ')),
                      response(delta('bad\x00text'), completed('bad\x00text')),
                      response(delta('bad'), completed('bad', output=[]))):
            with self.subTest(frame=frame):
                self.reply(frame)
                with self.assertRaises(cleanup.CleanupError) as error:
                    self.example()
                self.assertNotIn('invented-key', str(error.exception))

    def test_haiku_requires_end_turn(self):
        for stop in (None, 'max_tokens', 'refusal'):
            self.reply(json.dumps({'stop_reason': stop, 'content': [{'type': 'text', 'text': 'partial'}]}).encode())
            with self.assertRaises(cleanup.CleanupError):
                self.example('haiku')

    def test_never_log_server_errors_input_or_auth(self):
        for status in (302, 401, 429, 500):
            self.reply(b'invented-key', status)
            with self.assertRaisesRegex(cleanup.CleanupError, f'^Cleanup failed \\(HTTP {status}\\)$'):
                self.example()
        self.connection.request.side_effect = OSError('invented-key')
        with self.assertRaises(cleanup.CleanupError) as error:
            self.example()
        self.assertNotIn('invented-key', str(error.exception))

    def test_blank_input_and_oversize_input_never_leave_the_machine(self):
        for text in [' \n', 'é' * (cleanup.MAX_INPUT // 2 + 1)]:
            with self.assertRaises(cleanup.CleanupError):
                self.example(text=text)
        self.key.assert_not_called()
        self.connect.assert_not_called()

    def test_ordinary_text_adapter_writes_nothing_on_failure(self):
        with patch.object(cleanup.sys, 'stdin', Mock(buffer=io.BytesIO(b'utterance'))), \
                patch.object(cleanup.sys, 'stdout', Mock(buffer=io.BytesIO())) as output, \
                patch.object(cleanup.sys, 'stderr', io.StringIO()) as errors:
            self.reply(response(delta('partial')))
            self.assertEqual(cleanup.run(lambda text: self.example(text=text)), 1)
            self.assertEqual(output.buffer.getvalue(), b'')
            self.assertNotIn('utterance', errors.getvalue())
            self.assertNotIn('partial', errors.getvalue())

    def test_reply_and_event_limits(self):
        with patch.object(cleanup, 'MAX_EVENT', 16):
            for name in ['luna', 'haiku']:
                self.reply(b'x' * 17)
                with self.assertRaises(cleanup.CleanupError):
                    self.example(name)
        with patch.object(cleanup, 'MAX_STREAM', 16):
            self.reply(b': noop\n\n' * 5 + response(delta('yes'), completed('yes')))
            with self.assertRaises(cleanup.CleanupError):
                self.example()
