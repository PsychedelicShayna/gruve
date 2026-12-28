"""Offline runs only. No access to a real profile, provider or paste target."""
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event, Timer
from unittest import TestCase
from unittest.mock import patch

from . import nodes, trials
from ...service.pipeline import Home
from ...shape.filters import chain, gallery
from ...shape.filters.studio_fixture import populate


class TrialsTest(TestCase):
    def setUp(self):
        self.home = Home(Path(self.enterContext(TemporaryDirectory())))
        populate(self.home)
        self.root = self.home.presets
        self.folder = self.root/'empty'
        # Exercise the actual adapter in process, with its connection replaced.
        self.transmit = trials._transmit
        self.enterContext(patch.object(trials, '_transmit', side_effect=lambda r, stop: trials._call(r)))

    def attempt(self, name='empty', *, sample='  blue 🎨  ', stages=None, changes=None, **kw):
        doc = gallery.document(self.home, name)
        return trials.offline(self.home, name, doc['stamp'], stages, changes or [], sample,
                              references=doc['references'], **kw)

    def add(self, name, body, folder=None):
        path = (folder or self.folder)/name
        path.write_text(body)
        path.chmod(0o700)
        return path

    def test_pipeline_identifies_the_linked_provider_and_marks_downstream_text(self):
        with patch.object(nodes, 'preview', side_effect=AssertionError('Never run the provider script')):
            trial = self.attempt('parent')
        first, last = trial['steps']
        self.assertEqual((first['owner'], first['filename']), ('cleanup-haiku', '10-cleanup.py'))
        self.assertEqual(first['outcome'], 'skipped')
        self.assertIn('Anthropic', first['reason'])
        self.assertEqual(first['model'], 'claude-haiku-5-5')
        self.assertFalse(first['substituted'])
        self.assertTrue(last['substituted'] and trial['substituted'])
        self.assertEqual(trial['output'], 'blue 🎨')
        self.assertEqual(last['outcome'], 'ok')

    def test_new_file_reads_the_draft_prompt_and_only_its_folder(self):
        (self.root/'secret.txt').write_text('outside')
        prompt = self.folder/'system-prompt.md'
        prompt.write_text('saved')
        (self.folder/'notes.txt').write_text('!')
        body = """from pathlib import Path
def transform(text):
    assert not Path('secret.txt').exists()
    return text.strip() + Path('system-prompt.md').read_text() + Path('notes.txt').read_text()
"""
        result = self.attempt(stages=[dict(type='file', name='new.py'), dict(type='upper')],
                              changes=[dict(name='new.py', original=None, source=nodes.executable(body)),
                                       dict(name=prompt.name, original='saved', source=' draft')])
        self.assertTrue(result['ok'], result)
        self.assertEqual(result['output'], 'BLUE 🎨 DRAFT!')
        self.assertEqual(prompt.read_text(), 'saved')
        self.assertFalse((self.folder/'new.py').exists())
        self.assertEqual(gallery.document(self.home, 'empty')['stages'], [])
        self.assertEqual(self.home.preset(), 'parent')

    def test_shared_script_gets_only_its_own_companion_and_can_be_repeated(self):
        body = """from pathlib import Path
def transform(text):
    assert not Path('other.txt').exists()
    return text + Path(__file__).with_suffix('.md').read_text()
"""
        path = self.add('postfix', nodes.executable(body), self.root)
        path.with_suffix('.md').write_text('..')
        (self.root/'other.txt').write_text('private')
        result = self.attempt(sample='OK', stages=[dict(type='preset', name='postfix')] * 2)
        self.assertEqual(result['output'], 'OK....', result)
        self.assertFalse(result['substituted'])

    def test_unreferenced_file_removal_and_link_repair_are_only_drafts(self):
        script = self.add('name.py', nodes.STARTER)
        trial = self.attempt(stages=[dict(type='trim')],
                             changes=[dict(name=script.name, original=nodes.STARTER, source=None)])
        self.assertTrue(script.exists())
        self.assertEqual(trial['output'], 'blue 🎨')
        result = self.attempt('broken', stages=[dict(type='prefix', text='Proposed')])
        self.assertTrue(result['output'].startswith('Proposed'))
        self.assertIn('missing', gallery.document(self.home, 'broken')['error'])

    def test_command_and_shell_file_and_luna_are_never_launched(self):
        self.add('send.action', '#!/bin/sh\nexit 1\n')
        with patch.object(nodes, 'preview', side_effect=AssertionError('Unexpected launch')):
            result = self.attempt(stages=[dict(type='preset', name='disguised.py'),
                                          dict(type='file', name='send.action')])
            self.assertEqual([s['outcome'] for s in result['steps']], ['skipped', 'skipped'])
            self.assertEqual(result['steps'][-1]['kind'], 'command')
            result = self.attempt(stages=[dict(type='luna', mode='apply', context=False, repairs=True),
                                          dict(type='trim')])
            self.assertEqual(result['steps'][0]['kind'], 'luna')
            self.assertTrue(result['steps'][-1]['substituted'])

    def test_failure_stops_the_trial_and_names_the_owner(self):
        path = self.add('fails.py', nodes.STARTER.replace('return text', 'raise ValueError("oops")'))
        result = self.attempt(stages=[dict(type='file', name=path.name), dict(type='trim')])
        self.assertFalse(result['ok'])
        self.assertIn('oops', result['steps'][0]['reason'])
        self.assertEqual(result['steps'][0]['owner'], 'empty')
        self.assertEqual(result['steps'][1]['outcome'], 'skipped')
        self.assertFalse(result['output'])

    def test_stop_size_and_expansion_limits(self):
        stop = Event()
        stop.set()
        with self.assertRaisesRegex(ValueError, 'stopped'):
            self.attempt('parent', cancelled=stop)
        with self.assertRaisesRegex(ValueError, '256 KiB'):
            self.attempt(sample='é' * 140000)
        result = self.attempt(sample='0' * 16384, stages=[dict(type='replace', find='0', replace='1' * 16384)])
        self.assertFalse(result['ok'])
        self.assertIn('exceed', result['steps'][0]['reason'])

    def test_changed_document_and_new_link_require_current_versions(self):
        doc = gallery.document(self.home, 'empty')
        (self.root/'cleanup-haiku'/'system-prompt.md').write_text('changed')
        with self.assertRaises(gallery.Changed):
            trials.offline(self.home, 'empty', doc['stamp'], [dict(type='preset', name='cleanup-haiku')],
                           [], 'example', references=doc['references'])
        self.add('new.py', nodes.STARTER)
        with self.assertRaises(gallery.Changed):
            trials.offline(self.home, 'empty', doc['stamp'], [], [], 'example')

    def test_no_gallery_lock_is_held_while_testing(self):
        def probe(*args, **kwargs):
            with chain.lock(self.home, timeout=.1):
                return dict(output='finished', exit=0, stderr='')
        with patch.object(nodes, 'preview', side_effect=probe):
            self.assertEqual(self.attempt('standalone')['output'], 'finished')

    def test_only_the_reviewed_request_can_be_sent_and_the_draft_never_runs(self):
        source = (self.root/'cleanup-haiku'/'10-cleanup.py').read_text()
        with patch.dict('os.environ', CLEANUP_EFFORT='medium', CLEANUP_THINKING='disabled'):
            selected = trials.review(source, 'Reviewed prompt', '  sample words  ')
        self.assertNotIn('sample words', repr(selected))
        self.assertNotIn('Reviewed prompt', repr(selected))
        with patch.object(trials.cleanup, 'clean', return_value='accepted') as clean, \
                patch.object(nodes, 'preview', side_effect=AssertionError('No draft execution')), \
                patch.dict('os.environ', CLEANUP_EFFORT='high'):
            with self.assertRaises(ValueError):
                trials.send(selected)
            with self.assertRaises(ValueError):
                trials.send(selected, approved=1)
            with self.assertRaises(ValueError):
                trials.send(dict(provider='anthropic'), approved=True)
            clean.assert_not_called()
            self.assertEqual(trials.send(selected, approved=True), 'accepted')
            clean.assert_called_once_with('sample words', provider='anthropic', model='claude-haiku-5-5',
                                          prompt='Reviewed prompt', effort='medium', thinking='disabled')

    def test_openai_and_shared_templates_preserve_the_reviewed_service_and_prompt(self):
        for path in (self.root/'cleanup-luna'/'10-cleanup.py', self.root/'shared.py'):
            with patch.object(trials.cleanup, 'clean', return_value='fixed') as clean:
                selected = trials.review(path.read_text(), 'instruction', 'sample')
                self.assertEqual(selected.tier, 'priority')
                self.assertIsNone(selected.thinking)
                self.assertEqual(trials.send(selected, approved=True), 'fixed')
                clean.assert_called_once_with('sample', provider='openai', model='gpt-6-luna',
                                              prompt='instruction', effort='low', tier='priority')

    def test_online_review_rejects_unknown_scripts_bad_overrides_and_blank_samples(self):
        source = (self.root/'cleanup-haiku'/'10-cleanup.py').read_text()
        with patch.object(trials.cleanup, 'clean') as clean:
            for script, prompt, sample in ((source + 'print(1)', 'prompt', 'word'),
                                           (source, ' ', 'word'), (source, 'prompt', ' '),
                                           (nodes.STARTER, 'prompt', 'word')):
                with self.assertRaises(ValueError):
                    trials.review(script, prompt, sample)
            with patch.dict('os.environ', CLEANUP_EFFORT='invalid'):
                with self.assertRaises(ValueError):
                    trials.review(source, 'prompt', 'words')
            clean.assert_not_called()

    def test_the_request_on_the_wire_contains_only_the_reviewed_content(self):
        import io
        import json
        from ...shape.filters.test_cleanup import completed, delta, response
        source = (self.root/'cleanup-luna'/'10-cleanup.py').read_text()
        reviewed = trials.review(source, 'My new instructions\n', '  ok 🌐  ')
        with patch.object(trials.cleanup, 'load_key', return_value='synthetic'), \
                patch.object(trials.cleanup, '_connection') as connect:
            stream = io.BytesIO(response(delta('OK'), completed('OK')))
            stream.status = 200
            connect.return_value.getresponse.return_value = stream
            self.assertEqual(trials.send(reviewed, approved=True), 'OK')
            connect.assert_called_once_with('api.openai.com')
            method, path, data, _ = connect.return_value.request.call_args.args
            self.assertEqual((method, path), ('POST', '/v1/responses'))
            body = json.loads(data)
            self.assertEqual(body['instructions'], reviewed.prompt)
            self.assertEqual(body['input'], [{'role':'user', 'content':[
                {'type':'input_text', 'text':'<transcript>\nok 🌐\n</transcript>'}]}])
            self.assertEqual(body['model'], reviewed.model)
            self.assertEqual(body['service_tier'], reviewed.tier)
            self.assertNotIn('synthetic', str(body))

    def test_all_bundled_model_programs_skip_offline_and_do_not_stop_later_steps(self):
        with patch.object(nodes, '_try', side_effect=AssertionError('No network script launch')):
            for owner in ('cleanup-haiku', 'cleanup-luna', 'cleanup-xai', 'cleanup-codex'):
                with self.subTest(owner=owner):
                    trial = self.attempt(stages=[dict(type='preset', name=owner), dict(type='trim')])
                    self.assertTrue(trial['ok'])
                    self.assertEqual(trial['steps'][0]['outcome'], 'skipped')
                    self.assertTrue(trial['steps'][1]['substituted'])
                    self.assertEqual(trial['output'], 'blue 🎨')
            self.assertFalse(nodes.network_imports('# import socket\nimport urllib.parse'))
            self.assertTrue(nodes.network_imports('from urllib import request as url'))
            self.assertTrue(nodes.network_imports('from gruve.shape.filters import cleanup'))

    def test_stopping_and_timing_out_an_online_test_interrupt_the_worker(self):
        import sys
        source = (self.root/'cleanup-luna'/'10-cleanup.py').read_text()
        review = trials.review(source, 'instructions', 'content')
        stop = Event()
        with patch.object(trials, '_COMMAND', (sys.executable, '-c', 'import time; time.sleep(8)')):
            tick = Timer(.2, stop.set)
            tick.start()
            self.addCleanup(tick.join)
            with self.assertRaisesRegex(ValueError, 'stopped'):
                self.transmit(review, stop)
            with patch.object(trials.cleanup, 'TIMEOUT', .15), self.assertRaisesRegex(ValueError, 'timed out'):
                self.transmit(review, None)
            with self.assertRaisesRegex(ValueError, 'stopped'):
                trials.send(review, approved=True, cancelled=stop)

    def test_actual_transport_without_a_key_is_bounded_and_does_not_echo_the_sample(self):
        source = (self.root/'cleanup-luna'/'10-cleanup.py').read_text()
        review = trials.review(source, 'sensitive', 'private sample')
        with patch.dict('os.environ', XDG_CONFIG_HOME=str(self.home.root/'empty-config')), \
                self.assertRaisesRegex(ValueError, 'No usable openai API key') as error:
            self.transmit(review, None)
        self.assertNotIn('sensitive', str(error.exception))
        self.assertNotIn('private sample', str(error.exception))

    def test_unrelated_notes_are_omitted_with_a_warning_instead_of_aborting_the_trial(self):
        (self.folder/'bad.txt').write_bytes(b'\xff')
        (self.folder/'big.md').write_bytes(bytes(300000))
        for i in range(5):
            (self.folder/f'{i}.txt').write_bytes(b'A' * 256 * 1024)
        (self.folder/'system-prompt.md').write_text('prompt')
        self.add('script.py', nodes.executable("from pathlib import Path\n"
            "def transform(text):\n    return Path('system-prompt.md').read_text() + text\n"))
        result = self.attempt(sample='!', stages=[dict(type='file', name='script.py')])
        self.assertEqual(result['output'], 'prompt!')
        self.assertEqual(set(result['omitted']), {'empty/3.txt', 'empty/4.txt', 'empty/bad.txt', 'empty/big.md'})

    def test_earlier_notes_cannot_exhaust_the_space_for_a_later_script(self):
        for i in range(4):
            (self.folder/f'{i}.txt').write_bytes(b'A' * 256 * 1024)
        self.add('first.py', nodes.STARTER)
        # Simulate a nearly full snapshot with room for the scripts, then some notes.
        with patch.object(trials, '_MAX_FILES', 1024 * 1024 + len(nodes.STARTER.encode())):
            trial = self.attempt(stages=[dict(type='file', name='first.py'),
                                         dict(type='preset', name='standalone')])
        self.assertTrue(trial['ok'])
        self.assertEqual(trial['omitted'], ['empty/3.txt'])
        self.assertEqual(trial['output'], 'blue 🎨')
