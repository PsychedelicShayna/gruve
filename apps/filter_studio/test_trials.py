"""Offline runs only. No access to a real profile, provider or paste target."""
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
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
