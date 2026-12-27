import asyncio
import http.client
import os
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

from . import author, nodes, studio
from ...service.pipeline import Home, deliver
from ...shape.filters import chain


class NodeTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Home(folder.name)
        self.home.ensure()
        (self.home.presets / 'demo').mkdir()

    def save(self, name, source=nodes.STARTER):
        return nodes.request(self.home, 'demo', 'save', {
            'revision': chain.load(self.home, 'demo')['revision'], 'name': name,
            'stage': None, 'source': source})

    def test_codegen_is_the_only_automatic_role_and_explicit_models_are_preserved(self):
        self.assertEqual(author.default_model({'codegen': 'test', 'author': 'other'}), 'codegen')
        for roles in ({}, {'agent-author': 'test'}, {'CODEGEN': 'test', 'author': 'other'}, {'codegen': None}):
            self.assertEqual(author.default_model(roles), 'openai-codex/gpt-6.3-astra:low')
        self.assertEqual(author.model_arguments(author.FALLBACK),
                         ['--model=openai-codex/gpt-6.3-astra', '--thinking', 'low'])
        for model in ('codegen', 'provider/model:high', 'author'):
            self.assertEqual(author.model_arguments(model), ['--model=' + model])

    def test_node_cannot_escape_or_replace_an_existing_file(self):
        outside = self.home.root / 'outside.py'
        outside.write_text('untouched')
        (self.home.presets / 'link.py').symlink_to(outside)
        for name in ('../outside.py', str(outside), '.hidden.py', 'link.py', 'bad.action'):
            with self.subTest(name=name), self.assertRaises((ValueError, FileExistsError)):
                self.save(name)
        self.assertEqual(outside.read_text(), 'untouched')
        for path in ('presets/link.py', 'presets/../outside.py', 'source/.git/config'):
            with self.assertRaises(ValueError):
                author.reference(self.home, path)

    def test_unsaved_sample_does_not_change_active_delivery(self):
        result = self.save('clean.py', nodes.STARTER.replace('return text', 'return text.upper()'))
        chain.save(self.home, 'demo', result['doc']['revision'], [result['stage'], {'type': 'suffix', 'text': '!'}])
        self.home.select_preset('demo')
        output = self.home.root / 'output'
        capture = self.home.inputs / 'capture'
        capture.write_text(f'#!/bin/sh\ncat > "{output}"\n')
        capture.chmod(0o700)
        self.home.select_input('capture')
        sample = nodes.request(self.home, 'demo', 'try', {'source': nodes.STARTER, 'sample': 'hello'})
        self.assertEqual(sample['output'], 'hello')

        async def ignore(**kwargs):
            pass

        asyncio.run(deliver(self.home.resolve(), 'hello', ignore))
        self.assertEqual(output.read_text(), 'HELLO!')

    def test_author_writes_only_the_draft_and_reads_selected_references(self):
        agent = self.home.root / 'npi-nightly'
        agent.write_text('''#!/usr/bin/env python3
import json
import sys


def emit(**data):
    print(json.dumps(data), flush=True)


emit(type='ready')
tools = []
for line in sys.stdin:
    command = json.loads(line)
    if command['type'] == 'set_host_tools':
        tools = command['tools']
    if command['type'] == 'host_tool_result':
        emit(type='agent_end')
        continue
    emit(type='response', id=command['id'], success=True,
         data={'dumpTools': tools, 'model': {'id': 'example'}} if command['type'] == 'get_state' else {})
    if command['type'] == 'prompt':
        assert 'reference text' in command['message'] and 'prompt text' in command['message']
        emit(type='host_tool_call', toolName='write_node', id='write', arguments={'source': 'changed'})
''')
        agent.chmod(0o700)
        (self.home.presets / 'demo' / 'prompt.md').write_text('prompt text')
        self.save('saved.py')
        conversations = author.Conversations(self.home)
        self.addCleanup(conversations.close)

        with patch.dict(os.environ, PATH=str(self.home.root) + os.pathsep + os.environ['PATH']):
            key = conversations.request('send', {
                'model': 'typed-role', 'source': nodes.STARTER, 'message': 'edit',
                'prompts': ['presets/demo/prompt.md'],
                'files': [{'name': 'file.txt', 'text': 'reference text'}]})['chat']
            deadline = time.monotonic() + 5
            while True:
                result = conversations.request('poll', {'chat': key, 'cursor': 0})
                if not result['working']:
                    break
                if time.monotonic() >= deadline:
                    self.fail('author did not finish within 5 seconds')
                time.sleep(.01)
            self.assertIn({'source': 'changed'}, result['events'])
            self.assertEqual((self.home.presets / 'saved.py').read_text(), nodes.STARTER)
            conversations.request('stop', {'chat': key})

    def test_foreign_pages_cannot_start_agents_or_run_code(self):
        with studio.Studio(self.home, 'demo') as server:
            thread = threading.Thread(target=server.serve_forever, args=(0.01,))
            thread.start()
            try:
                for endpoint in ('chat/send', 'node/try'):
                    for headers in ({}, {'Origin': 'https://other.invalid'}, {'Sec-Fetch-Site': 'cross-site'}):
                        if headers:
                            headers['X-Studio-Token'] = server.token
                        conn = http.client.HTTPConnection(server.host, timeout=3)
                        conn.request('POST', '/api/' + endpoint, '{}', headers)
                        self.assertEqual(conn.getresponse().status, 403)
                        conn.close()
            finally:
                server.shutdown()
                thread.join()
