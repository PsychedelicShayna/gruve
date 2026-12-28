import asyncio
import http.client
import json
import os
import tempfile
import threading
import time
import unittest
from unittest.mock import Mock, patch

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

    def test_transform_adapter_round_trips_without_evaluating_source(self):
        self.assertEqual(nodes.function_body(nodes.STARTER), nodes.FUNCTION)
        body = 'raise RuntimeError("do not import")\n' + nodes.FUNCTION.rstrip()
        self.assertEqual(nodes.function_body(nodes.executable(body)), body)
        self.assertIsNone(nodes.function_body('#!/usr/bin/env python3\n' + body))
        self.assertIsNone(nodes.function_body(nodes.STARTER + '# user adapter\n'))
        for invalid in ('', 'def transform(): pass', 'def transform(x, y): pass',
                        'async def transform(text): pass', nodes.FUNCTION * 2, 'def transform(*args): pass'):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, 'transform'):
                nodes.executable(invalid)
        with self.assertRaises(SyntaxError):
            nodes.executable('def transform(')

    def test_function_filter_runs_alone_or_linked_with_helpers_and_unicode(self):
        body = ('def tidy(t):\n    return t.strip().upper()\n\n'
                'def transform(text: str) -> str:\n    return tidy(text) + " 🪐"\n')
        result = self.save('new.py', nodes.executable(body))
        doc = chain.save(self.home, 'demo', result['doc']['revision'], [result['stage']])
        self.assertEqual(doc['stages'], [result['stage']])
        sample = nodes.request(self.home, 'demo', 'try', {'source': nodes.executable(body), 'sample': ' mañana '})
        self.assertEqual(sample, {'output': 'MAÑANA 🪐', 'stderr': '', 'exit': 0})

    def test_codegen_is_the_only_automatic_role_and_explicit_models_are_preserved(self):
        self.assertEqual(author.default_model({'codegen': 'test', 'author': 'other'}), 'codegen')
        for roles in ({}, {'agent-author': 'test'}, {'CODEGEN': 'test', 'author': 'other'}, {'codegen': None}):
            self.assertEqual(author.default_model(roles), 'openai-codex/gpt-6.3-astra:low')
        self.assertEqual(author.model_arguments(author.FALLBACK),
                         ['--model=openai-codex/gpt-6.3-astra', '--thinking', 'low'])
        for model in ('codegen', 'provider/model:high', 'author'):
            self.assertEqual(author.model_arguments(model), ['--model=' + model])

    def test_sample_traceback_uses_function_editor_lines(self):
        body = 'def transform(text):\n    return 1 / 0\n'
        with patch.object(nodes, '_try') as run:
            nodes.preview(nodes.executable(body), '', threading.Event())
        self.assertTrue(run.call_args.args[0].startswith(body))
        self.assertEqual(run.call_args.kwargs['filename'], 'node.py')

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

    def test_python_requires_a_real_interpreter_not_a_filename(self):
        paths = [self.home.presets / "demo", self.home.presets]
        for index, folder in enumerate(paths):
            for name, script in [('script', nodes.STARTER), ('file.py', '#!/bin/sh\ncat\n'),
                                 ('fake.py', '#!/bin/echo python\n'), ('z-action.action', nodes.STARTER)]:
                path = folder / f'{index}-{name}'
                path.write_text(script)
                path.chmod(0o700)
        result = nodes.request(self.home, 'demo', 'list', {})
        for index, kind in enumerate(('file', 'preset')):
            stage = dict(type=kind, name=f"{index}-script")
            self.assertIn(stage, result['nodes'])
            self.assertEqual(nodes.request(self.home, 'demo', 'open', dict(stage=stage))['source'], nodes.STARTER)
            for wrong in ('file.py', 'fake.py', 'z-action.action'):
                with self.assertRaises(ValueError):
                    nodes.request(self.home, 'demo', 'open', dict(stage=dict(type=kind, name=f'{index}-{wrong}')))
        with self.assertRaisesRegex(ValueError, 'interpreter'):
            self.save('impostor.py', '#!/bin/echo python\n')

    def test_open_validates_just_the_requested_node_and_selected_pipeline(self):
        self.save('plain.py')
        self.save('linked.py')
        sidecar = chain.manifest(self.home.presets / 'linked.py')
        sidecar.write_text('{"version":1,"stages":[{"type":"file","name":"self"}]}')
        local = self.home.presets / 'demo' / 'local'
        local.write_text(nodes.STARTER)
        local.chmod(0o700)
        offered = nodes.request(self.home, 'demo', 'list', {})['nodes']

        def open_node(kind, name, **extra):
            stage = dict(type=kind, name=name, **extra)
            return nodes.request(self.home, 'demo', 'open', dict(stage=stage))['source']

        with patch.object(chain, '_available', side_effect=AssertionError('rebuilt the menu')):
            for choice in offered:
                self.assertEqual(open_node(choice['type'], choice['name']), nodes.STARTER)
            for kind, name in [('file', 'plain.py'), ('preset', 'linked.py'), ('preset', 'demo'),
                               ('preset', 'demo/local'), ('file', '../plain.py'), ('other', 'local')]:
                with self.subTest(kind=kind, name=name), self.assertRaises(ValueError):
                    open_node(kind, name)
            with self.assertRaises(ValueError):
                open_node('file', 'local', other=True)
            chain.manifest(local.parent).write_text('{')
            with self.assertRaisesRegex(ValueError, 'manifest'):
                open_node('preset', 'plain.py')

    def test_changed_interpreter_during_an_open_does_not_return_a_different_file(self):
        self.save('old.py')
        path = self.home.presets / 'old.py'
        is_script = nodes.source_files.python_script

        def replace(target):
            result = is_script(target)
            path.write_text('#!/bin/sh\nexit 1\n')
            return result

        with patch.object(nodes.source_files, 'python_script', side_effect=replace):
            with self.assertRaisesRegex(ValueError, 'changed'):
                nodes.request(self.home, 'demo', 'open', dict(stage=dict(type='preset', name='old.py')))

    def test_web_sample_uses_the_same_isolation_as_the_desktop(self):
        with patch.object(nodes, 'preview', return_value={'output': 'ok'}) as preview:
            result = nodes.request(self.home, 'demo', 'try', dict(source=nodes.STARTER, sample='hi'))
        self.assertEqual(result['output'], 'ok')
        preview.assert_called_once_with(nodes.STARTER, 'hi', None)

    def test_a_stale_draft_can_only_be_saved_as_a_new_copy(self):
        saved = self.save('saved.py')
        original = self.home.presets / 'saved.py'
        original.write_text(nodes.STARTER + '# external edit\n')
        body = {'revision': saved['doc']['revision'], 'stage': saved['stage'],
                'original': nodes.STARTER, 'source': nodes.STARTER + '# my edit\n'}
        with self.assertRaisesRegex(ValueError, 'Clone'):
            nodes.request(self.home, 'demo', 'save', body)
        body.update(stage=None, name='saved.py')
        with self.assertRaises((ValueError, FileExistsError)):
            nodes.request(self.home, 'demo', 'save', body)
        body['name'] = 'mine.py'
        copy = nodes.request(self.home, 'demo', 'save', body)
        self.assertTrue(copy['changed'])
        self.assertEqual(original.read_text(), nodes.STARTER + '# external edit\n')
        self.assertEqual((self.home.presets / 'mine.py').read_text(), body['source'])

    def test_sample_drains_both_pipes_and_bounds_their_combined_size(self):
        sample = 'é' * 150000
        result = nodes._try("import sys; sys.stderr.write('e'*300000); print(sys.stdin.read())", sample)
        self.assertEqual(result['output'], sample + '\n')
        self.assertEqual(result['stderr'], 'e' * 300000)
        with self.assertRaisesRegex(ValueError, '1 MiB'):
            nodes._try("import sys; sys.stderr.write('e'*600000); print('x'*600000)", '')

    def test_stop_interrupts_a_sample_even_if_it_closed_its_output(self):
        stop = threading.Event()
        timer = threading.Timer(0.15, stop.set)
        timer.start()
        self.addCleanup(timer.join)
        with self.assertRaisesRegex(ValueError, 'Sample stopped'):
            nodes._try("import os, time; os.close(1); os.close(2); time.sleep(5)", '', cancelled=stop)

    def test_preview_preserves_the_filename_and_only_the_supplied_text_files(self):
        script = """#!/usr/bin/env python3
import os, sys
from pathlib import Path
from gruve.shape.filters.prelude import filter_text
assert not Path('/home').exists()
assert 'GRUVE_TEST_PRIVATE' not in os.environ
assert Path(__file__).name == 'my draft.py'
text = Path(__file__).with_suffix('.md').read_text()
assert not os.access('my draft.md', os.W_OK)
filter_text(lambda sample: sample + text + Path('notes.txt').read_text())
"""
        with patch.dict(os.environ, GRUVE_TEST_PRIVATE='private'):
            result = nodes.preview(script, 'a', None, filename='my draft.py',
                                   companions={'my draft.md':'–b', 'notes.txt':'–c'})
        self.assertEqual(result, dict(output='a–b–c', stderr='', exit=0))

    def test_preview_rejects_unsafe_names_and_oversized_fixtures_before_launch(self):
        with patch.object(nodes.subprocess, 'Popen') as launch:
            for filename in ('../file.py', 'gruve', '.file', '/tmp/sample.py', 'deliver.action'):
                with self.assertRaises(ValueError):
                    nodes.preview(nodes.STARTER, '', None, filename=filename)
            for name in ('../notes.md', '.settings.md', '/notes.txt', 'test.py', 'node.py'):
                with self.assertRaises(ValueError):
                    nodes.preview(nodes.STARTER, '', None, companions={name:'draft'})
            with self.assertRaises(ValueError):
                nodes.preview(nodes.STARTER, '', None, companions={'file.txt':'x' * (1024*1024 + 1)})
            launch.assert_not_called()

    def test_preview_skips_known_network_adapters_even_in_standalone_mode(self):
        source = (self.home.presets/'cleanup-haiku'/'10-cleanup.py').read_text()
        with patch.object(nodes.subprocess, 'Popen') as launch:
            result = nodes.preview(source, 'example', None)
            self.assertTrue(result['skipped'])
            self.assertIn('anthropic', result['stderr'])
            self.assertEqual(result['output'], 'example')
            launch.assert_not_called()

    def test_bad_bytes_and_the_trial_deadline_match_real_delivery_constraints(self):
        with self.assertRaisesRegex(ValueError, 'invalid UTF-8'):
            nodes.preview(r"import sys; sys.stdout.buffer.write(b'\xff')", '', None)
        with self.assertRaisesRegex(ValueError, 'trial took too long'):
            nodes.preview("import time; time.sleep(2)", '', None, deadline=time.monotonic() + .1)

    def test_preview_caps_total_scratch_space_and_keeps_the_root_read_only(self):
        source = """import os
from pathlib import Path
for path in ['/', '/dev', '/dev/shm', '/draft']:
    assert not os.access(path, os.W_OK)
try:
    for i in range(12):
        Path(f'/tmp/{i}').write_bytes(bytes(1024 * 1024))
except OSError as exc:
    print(exc.errno)
"""
        result = nodes.preview(source, '', None)
        self.assertEqual(result['exit'], 0, result['stderr'])
        self.assertEqual(result['output'].strip(), '28')  # ENOSPC, despite individually small files.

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

    def test_only_write_node_can_preview_a_draft_and_it_does_not_publish(self):
        chat = author.Chat.__new__(author.Chat)
        chat.lock = threading.Lock()
        chat.working = True
        chat.events = []
        chat.process = unittest.mock.Mock()
        chat.process.poll.return_value = None
        chat.path = self.home.root / 'draft.py'
        chat.path.write_text(nodes.STARTER)
        source = '#!/usr/bin/env python3\nprint("mañana")\n'

        def stream(name, delta='', start=False):
            chat._progress({'type': 'toolcall_start' if start else 'toolcall_delta', 'contentIndex': 1,
                            'partial': {'content': [{}, {'name': name}]}, 'delta': delta})
            return chat.poll(0)

        stream('read_reference', start=True)
        self.assertFalse(stream('read_reference', json.dumps({'source': source}))['preview'])
        stream('write_node', start=True)
        partial = json.dumps({'source': source})[:-2]
        for character in partial:
            status = stream('write_node', character)
            self.assertEqual(status['activity'], 'write_node')
            self.assertTrue(source.startswith(status['preview']))
        self.assertEqual(status['preview'], source)
        self.assertEqual(stream('write_node', '"}')['preview'], source)
        self.assertEqual(chat.path.read_text(), nodes.STARTER)
        self.assertEqual(chat.events, [])
        chat.working = False
        self.assertFalse(chat.poll(0)['preview'])

    def test_a_dead_author_allows_a_fresh_send_without_replaying_the_message(self):
        conversations = author.Conversations(self.home)
        self.addCleanup(conversations.close)
        body = {'source': nodes.STARTER, 'message': 'edit'}
        with patch.object(author, 'Chat') as factory:
            chat = factory.return_value
            chat.process.poll.return_value = None
            key = conversations.request('send', body)['chat']
            chat.process.poll.return_value = 1
            self.assertTrue(conversations.request('send', dict(body, chat=key))['ended'])
            self.assertTrue(conversations.request('send', dict(body, chat=key))['ended'])
            self.assertTrue(conversations.request('poll', {'chat': key, 'cursor': 0})['ended'])
            self.assertEqual(conversations.request('stop', {'chat': key}), {})
            chat.close.assert_called_once()
            chat.prompt.assert_called_once()
            chat.process.poll.return_value = None
            self.assertNotEqual(conversations.request('send', body)['chat'], key)

    def test_stop_cleans_up_even_when_the_terminated_pipe_cannot_flush(self):
        chat = author.Chat.__new__(author.Chat)
        chat.cancelled = threading.Event()
        chat.process, chat.thread, chat.errors, chat.folder = Mock(), Mock(), Mock(), Mock()
        chat.process.stdin.close.side_effect = BrokenPipeError
        chat.close()
        self.assertTrue(chat.cancelled.is_set())
        chat.thread.join.assert_called_once()
        chat.process.stdout.close.assert_called_once()
        chat.errors.close.assert_called_once()
        chat.folder.cleanup.assert_called_once()

    def test_aborted_first_request_releases_its_process(self):
        conversations = author.Conversations(self.home)
        with patch.object(author, 'Chat') as factory:
            process = factory.return_value
            process.process.poll.return_value = None
            process.prompt.side_effect = BrokenPipeError
            with self.assertRaises(BrokenPipeError):
                conversations.request('send', {'source': '', 'message': 'edit'})
            process.close.assert_called_once()
            self.assertFalse(conversations.chats)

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
