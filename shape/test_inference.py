"""NeoProxy authoring requests use only local TLS and complete assistant output."""
import json
import os
from pathlib import Path
import ssl
import unittest
from unittest.mock import patch

from . import inference


def reply(*parts, status='completed'):
    return json.dumps({'status': status, 'output': [
        {'type': 'reasoning', 'summary': [{'text': 'not an answer'}]},
        {'type': 'message', 'role': 'assistant', 'content': [
            {'type': 'output_text', 'text': text} for text in parts]},
    ]}).encode()


class InferenceTest(unittest.TestCase):
    def setUp(self):
        self.key = self.enterContext(patch.object(inference, 'load_key', return_value='fixture-key'))
        self.tls = self.enterContext(patch.object(inference.ssl, 'SSLContext'))
        self.connect = self.enterContext(patch.object(inference.http.client, 'HTTPSConnection'))
        self.conn = self.connect.return_value
        self.response = self.conn.getresponse.return_value
        self.response.status = 200

    @patch.dict(os.environ, XDG_CONFIG_HOME='/fixture', HTTPS_PROXY='https://not-used.invalid')
    def test_priority_models_and_exact_text(self):
        self.response.read.return_value = reply('  hello', ' world\n')
        for call, model, extra in [(inference.generate, 'gpt-6.3-astra', {'reasoning': {'effort': 'medium'}}),
                                   (inference.code, 'gpt-6.1-terra', {})]:
            with self.subTest(model=model):
                self.assertEqual(call('rules', 'user text'), '  hello world\n')
                self.tls.assert_called_with(ssl.PROTOCOL_TLS_CLIENT)
                self.tls.return_value.load_verify_locations.assert_called_with(
                    cafile=Path('/fixture/neoproxy/tls/root-ca.crt'))
                self.key.assert_called_with('neoproxy')
                self.connect.assert_called_with('127.0.0.1', 8800, context=self.tls.return_value, timeout=180)
                method, path, body, headers = self.conn.request.call_args.args
                self.assertEqual((method, path), ('POST', '/v1/responses'))
                self.assertEqual(headers, {'Authorization': 'Bearer fixture-key', 'Content-Type': 'application/json'})
                self.assertEqual(json.loads(body), {'model': f'neoproxy/codex/{model}', 'instructions': 'rules', 'input': 'user text',
                                                     'service_tier': 'priority', 'stream': False, 'store': False, **extra})
        self.assertEqual(self.conn.close.call_count, 2)

    def test_rejects_partial_refused_empty_and_invalid_replies(self):
        refusal = {'type': 'refusal', 'refusal': 'private'}
        mixed = json.loads(reply('partial'))
        mixed['output'][1]['content'].append(refusal)
        for body in (reply('partial', status='incomplete'), json.dumps(mixed).encode(), reply(' '),
                     reply(None), b'not json', b'{}', b'null'):
            self.response.read.return_value = body
            with self.assertRaisesRegex(RuntimeError, '^NeoProxy gpt-6.1-terra: expected a completed text response$'):
                inference.code('private', 'private')

    def test_redirect_is_not_followed_or_echoed(self):
        self.response.status = 307
        self.response.reason = 'private'
        with self.assertRaisesRegex(RuntimeError, '^NeoProxy gpt-6.3-astra: HTTP 307$'):
            inference.generate('private', 'private')
        self.conn.request.assert_called_once()
        self.response.read.assert_not_called()
        self.conn.close.assert_called_once()

    def test_tls_failure_never_retries_or_exposes_details(self):
        self.conn.request.side_effect = ssl.SSLError('fixture-key private')
        with self.assertRaisesRegex(RuntimeError, '^NeoProxy gpt-6.1-terra: local TLS connection failed$'):
            inference.code('private', 'private')
        self.connect.assert_called_once()
        self.conn.close.assert_called_once()
