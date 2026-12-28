"""The browser works against a temporary gallery over an authenticated loopback connection."""
from contextlib import closing
import http.client
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch

from . import browser, nodes, studio
from ...service.pipeline import Home
from ...shape.filters import gallery
from ...shape.filters.studio_fixture import populate


class BrowserTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(self.root/'settings')
        populate(self.home)
        self.server = self.enterContext(studio.Studio(self.home, 'parent', runtime=self.root/'runtime'))
        self.thread = threading.Thread(target=self.server.serve_forever, args=(.01,))
        self.thread.start()
        self.addCleanup(self.thread.join)
        self.addCleanup(self.server.shutdown)

    def call(self, route, body=None, *, status=200, headers=None):
        with closing(http.client.HTTPConnection(self.server.host, timeout=5)) as conn:
            conn.request('GET' if body is None else 'POST', '/api/' + route,
                         json.dumps(body) if body is not None else None,
                         {'Content-Type':'application/json', 'X-Studio-Token': self.server.token, **(headers or {})})
            response = conn.getresponse()
            data = json.loads(response.read())
            self.assertEqual(response.status, status, (route, data))
            self.assertEqual(response.getheader('Cache-Control'), 'no-store')
            return data

    def document(self, name):
        return self.call('document', dict(name=name))

    def save(self, doc, stages=None, changes=None, **kw):
        return self.call('save', dict(name=doc['name'], stamp=doc['stamp'], references=doc['references'],
                                      stages=stages, changes=changes or []), **kw)

    def test_no_session_or_foreign_site_can_read_or_publish_a_document(self):
        for headers in ({'X-Studio-Token':''}, {'X-Studio-Token':'wrong'}, {'Sec-Fetch-Site':'cross-site'},
                        {'Origin':'http://other.invalid'}, {'Host':'other.invalid'}):
            for path, body in (('gallery', None), ('document', dict(name='parent')),
                               ('create', dict(name='other')), ('try', {}), ('read', {}), ('status', None)):
                self.call(path, body, headers=headers, status=403)
        self.assertFalse((self.home.presets/'other').exists())

    def test_owners_survive_navigation_in_two_tabs_and_non_python_suffixes(self):
        rows = self.call('gallery')
        self.assertEqual(rows['selected'], 'parent')
        library = {item['name']:item for item in rows['items']}
        self.assertTrue(library['cleanup-haiku']['active'])
        self.assertEqual(library['disguised.py']['kind'], 'executable')
        for name, provider in (('cleanup-haiku','anthropic'), ('cleanup-luna','openai')):
            doc = self.document(name)
            entry = doc['entries'][0]
            self.assertEqual(entry['model']['provider'], provider)
            source = self.call('read', dict(name=name, filename='10-cleanup.py'))
            self.assertEqual(source['stamp'], doc['stamp'])
            self.assertIn(f"provider='{provider}'", source['source'])
            self.assertEqual(self.call('chain?name=' + name)['name'], name)
            self.assertEqual(self.call('node/open', {'selected':name, 'stage':doc['stages'][0]})['source'],
                             source['source'])
        self.assertEqual(self.call('chain')['name'], 'parent')
        for name, filename in (('../keys','file.py'), ('cleanup-luna','../keys/file.py'),
                               ('disguised.py','disguised.py'), ('parent','.chain.json')):
            self.assertIn('error', self.call('read', dict(name=name, filename=filename), status=400 if
                                            name != '../keys' else 409))
        self.call('chain?name=empty&name=parent', status=400)

    def test_repair_without_running_any_steps_and_check_the_version(self):
        doc = self.document('broken')
        self.assertIn('missing', doc['error'])
        fixed = self.save(doc, [dict(type='trim')])
        self.assertFalse(fixed['error'])
        self.assertEqual(self.save(doc, [], status=409)['kind'], 'changed')
        self.assertEqual(self.document('broken')['stages'], [dict(type='trim')])
        self.assertEqual(self.home.preset(), 'parent')

    def test_web_cannot_grant_consent_edit_active_links_or_publish_executables(self):
        active = self.document('cleanup-haiku')
        self.assertEqual(self.save(active, [], status=409)['kind'], 'native')
        empty = self.document('empty')
        change = dict(name='test.py', source=nodes.STARTER, original=None)
        self.assertEqual(self.save(empty, [], [change], status=409)['kind'], 'native')
        luna = dict(type='luna', mode='apply', repairs=False, context=False)
        self.assertEqual(self.save(empty, [luna], status=409)['kind'], 'native')
        self.call('save', dict(name='empty', stamp=empty['stamp'], changes=[], stages=[luna], native=True,
                               allow_luna=True), status=400)
        self.call('node/save', {}, status=400)
        chain = self.call('chain')
        with patch.object(browser.handoff, 'decide', return_value=False):
            self.assertEqual(self.call('chain', dict(revision=chain['revision'], stages=[]), status=409)['kind'],
                             'declined')
        self.call('send', {}, status=404)
        self.call('keys', {}, status=404)
        self.call('keys', status=400)
        self.assertEqual(self.document('empty')['stages'], [])
        self.assertFalse((self.home.presets/'empty'/'test.py').exists())

    def test_status_drops_recorded_text_and_errors_and_distinguishes_provider_from_mode(self):
        row = dict(id=4, started=1.0, preset='editor', raw='private', text='private')
        state = dict(engine='segments-assemblyai', state='recording', error='private', usage={'text':'private'},
                     recording_plan=row, queue=[row])
        with patch.object(browser, 'request', return_value=state):
            data = self.call('status')
        self.assertEqual(data['mode'], 'Segmented')
        self.assertEqual(data['provider'], 'assemblyai')
        self.assertEqual(data['timing'], 'While speaking')
        self.assertEqual(data['recording_plan']['preset'], 'editor')
        self.assertEqual(data['selection']['preset'], 'parent')
        self.assertNotIn('private', str(data))
        self.assertFalse(self.call('status')['online'])
        self.assertEqual(self.call('review', dict(name='cleanup-luna'))['step_info'][0]['model'], 'gpt-6-luna')

    def test_draft_changes_and_the_offline_trial_do_not_save_or_deliver(self):
        doc = self.document('empty')
        new = dict(name='text.py', source=nodes.STARTER.replace('return text','return text.upper()'), original=None)
        stages = [dict(type='file', name='text.py'), dict(type='preset', name='parent')]
        reply = self.call('try', dict(name='empty', stamp=doc['stamp'], changes=[new], stages=stages,
                                     references=doc['references'], sample='  text  ', id='A'))
        self.assertTrue(reply['ok'])
        self.assertEqual(reply['output'], 'TEXT')
        self.assertTrue(reply['substituted'])
        self.assertFalse((self.home.presets/'empty'/'text.py').exists())
        self.assertEqual(doc['stamp'], self.document('empty')['stamp'])
        with self.server.browser.sample('current') as stop:
            self.assertFalse(self.call('stop', dict(id='old'))['stopped'])
            self.assertFalse(stop.is_set())
            self.assertTrue(self.call('stop', dict(id='current'))['stopped'])
            self.assertTrue(stop.is_set())

    def test_model_form_does_not_modify_another_copy_of_the_same_filename(self):
        source = self.call('read', dict(name='cleanup-haiku', filename='10-cleanup.py'))['source']
        modified = self.call('model', dict(source=source, changes=dict(effort='medium')))
        self.assertEqual(modified['model']['effort'], 'medium')
        self.assertNotIn('CLEANUP_EFFORT', modified['source'])
        self.call('model', dict(source=source, changes=dict(effort='minimal')), status=400)
        self.assertEqual(self.call('read', dict(name='cleanup-haiku', filename='10-cleanup.py'))['source'], source)
        self.assertEqual(self.document('cleanup-luna')['entries'][0]['model']['provider'], 'openai')
        self.assertIsNone(self.call('model', dict(source=nodes.STARTER))['model'])

    def test_pipeline_file_operations_use_the_same_gallery(self):
        doc = self.call('create', dict(name='new'))
        duplicate = self.call('duplicate', dict(name='new', stamp=doc['stamp'], new_name='copy'))
        renamed = self.call('rename', dict(name='copy', stamp=duplicate['stamp'], new_name='renamed'))
        receipt = self.call('trash', dict(name='renamed', stamp=renamed['stamp']))
        self.assertEqual(self.call('trash')['items'][0]['id'], receipt['id'])
        self.assertEqual(gallery.document(self.home, 'new')['name'], 'new')

    def native(self, operation, data, **kw):
        return self.call('native', dict(op=operation, data=data), **kw)

    def test_native_dialog_receives_the_owned_script_and_cannot_publish_a_stale_review(self):
        name = 'cleanup-haiku'
        doc = self.document(name)
        source = self.call('read', dict(name=name, filename='10-cleanup.py'))['source']
        new = source + '# command approved in the native client\n'
        data = dict(name=name, stamp=doc['stamp'], stages=None,
                    changes=[dict(name='10-cleanup.py', original=source, source=new)])
        other = self.home.presets/'cleanup-luna'/'10-cleanup.py'
        other_source = other.read_text()
        with patch.object(browser.handoff, 'decide', return_value=False) as review:
            self.assertEqual(self.native('save', data, status=409)['kind'], 'declined')
            proposal = review.call_args.args[2]
            self.assertEqual(proposal['name'], name)
            self.assertTrue(proposal['active'])
            self.assertIn('parent', proposal['callers'])
            self.assertEqual(proposal['changes'], data['changes'])
        path = self.home.presets/name/'10-cleanup.py'
        self.assertEqual(path.read_text(), source)

        def move_while_reading(*_):
            path.write_text(source + '# changed in another window')
            return True
        with patch.object(browser.handoff, 'decide', side_effect=move_while_reading):
            self.assertEqual(self.native('save', data, status=409)['kind'], 'changed')
        self.assertTrue(path.read_text().endswith('another window'))
        path.write_text(source)
        data['stamp'] = self.document(name)['stamp']
        with patch.object(browser.handoff, 'decide', return_value=True):
            self.assertEqual(self.native('save', data)['name'], name)
        self.assertEqual(path.read_text(), new)
        self.assertEqual(other.read_text(), other_source)
        self.assertEqual(self.home.preset(), 'parent')

    def test_apply_checks_the_reviewed_version_and_keeps_the_real_landing_receipt(self):
        choice = self.call('review', dict(name='cleanup-luna'))
        current = {'id': 1, 'started': 2.5}
        data = dict(name='cleanup-luna', method=choice['method'], revision=choice['revision'], current=current)
        forecast = dict(applied='current', recording_plan=current, reason='Available')
        landed = dict(applied='next', recording_plan=None, reason='That recording ended')
        with patch.object(browser, 'request', side_effect=[forecast, landed]) as wire, \
                patch.object(browser.handoff, 'decide', return_value=True):
            reply = self.native('apply', data)
            self.assertEqual(reply['applied'], 'next')
            self.assertEqual(reply['reason'], landed['reason'])
            self.assertEqual(wire.call_args_list[0].args[1]['current'], current)
            self.assertTrue(wire.call_args_list[0].args[1]['preview'])
            self.assertEqual(wire.call_args_list[1].args[1]['current'], current)
            self.assertFalse(wire.call_args_list[1].args[1]['preview'])
        with patch.object(browser, 'request', side_effect=[landed, landed]) as wire, \
                patch.object(browser.handoff, 'decide', return_value=True):
            self.native('apply', data)
            self.assertIsNone(wire.call_args_list[1].args[1]['current'])
        with patch.object(browser.handoff, 'decide') as review:
            self.native('apply', {**data, 'revision':'stale'}, status=409)
            self.native('apply', {**data, 'allow_luna':True}, status=400)
            self.native('apply', {**data, 'current':{'id':True,'started':0}}, status=400)
            self.native('send', {}, status=400)
            review.assert_not_called()

    def test_an_offline_preview_is_read_only_until_confirmed_on_the_desktop(self):
        choice = self.call('review', dict(name=None))
        data = dict(name=None, method=choice['method'], revision=choice['revision'])
        self.assertEqual(self.call('preview', data)['applied'], 'next')
        self.assertEqual(self.home.preset(), 'parent')
        with patch.object(browser.handoff, 'decide', return_value=False):
            self.native('apply', data, status=409)
        self.assertEqual(self.home.preset(), 'parent')
        with patch.object(browser.handoff, 'decide', return_value=True):
            self.assertEqual(self.native('apply', data)['applied'], 'next')
        self.assertIsNone(self.home.preset())

    def test_no_key_entry_or_arbitrary_file_command_is_accepted_by_the_handoff(self):
        with patch.object(browser.handoff, 'decide', return_value=True) as review:
            for data in (dict(page='shell'), dict(page='keys', value='x'), dict(page='studio', name='parent',
                        filename='../key'), dict(page='studio', name='parent', command='other')):
                self.native('open', data, status=400)
            review.assert_not_called()
            self.assertTrue(self.native('open', dict(page='studio', name='cleanup-haiku',
                                                   filename='10-cleanup.py'))['opened'])
            self.assertTrue(self.native('open', dict(page='keys'))['opened'])
            self.assertEqual(review.call_count, 2)

    def test_native_creation_and_restore_return_to_the_originating_document(self):
        payload = dict(name='greeting.py', source=nodes.STARTER)
        with patch.object(browser.handoff, 'decide', return_value=False):
            self.native('create-script', payload, status=409)
        self.assertFalse((self.home.presets/'greeting.py').exists())
        with patch.object(browser.handoff, 'decide', return_value=True):
            created = self.native('create-script', payload)
            receipt = self.call('trash', dict(name='greeting.py', stamp=created['stamp']))
            restored = self.native('restore', dict(id=receipt['id']))
            self.assertEqual(restored['name'], created['name'])
        self.assertEqual(self.call('gallery')['selected'], 'parent')
        self.assertEqual(self.home.preset(), 'parent')

    def test_one_open_review_cannot_be_displaced_by_another_tab(self):
        with self.server.browser.dialog:
            self.assertEqual(self.native('open', dict(page='keys'), status=409)['kind'], 'busy')
        with patch.object(browser.handoff, 'decide', return_value=True):
            self.server.browser.close()
            self.assertEqual(self.native('open', dict(page='privacy'), status=409)['kind'], 'declined')

    def test_restore_approval_covers_the_file_seen_in_trash(self):
        doc = gallery.create_script(self.home, 'old.py', nodes.STARTER)
        receipt = gallery.trash(self.home, doc['name'], doc['stamp'])
        target = self.home.presets / '.trash' / receipt['id'] / 'files' / 'old.py'

        def replace_during_review(*_):
            target.write_text(nodes.STARTER + '# another edit')
            return True

        with patch.object(browser.handoff, 'decide', side_effect=replace_during_review):
            self.assertEqual(self.native('restore', dict(id=receipt['id']), status=409)['kind'], 'changed')
        self.assertTrue(target.exists())
        self.assertFalse((self.home.presets/'old.py').exists())

    def test_canvas_preserves_the_reviewed_owners_and_linked_document(self):
        (self.home.presets/'shared.md').write_text('Synthetic instructions')
        for owner, stage in [('cleanup-haiku', dict(type='file', name='10-cleanup.py')),
                             ('shared.py', dict(type='preset', name='shared.py'))]:
            selected = 'cleanup-haiku'
            doc = self.call('chain?name=' + selected)
            original = self.call('node/open', dict(selected=selected, stage=stage))['source']
            pending = dict(selected=selected, revision=doc['revision'], stage=stage, original=original,
                           source=original + '# checked\n', name='wrong.py')
            with patch.object(browser.handoff, 'decide', return_value=False) as ask:
                self.assertEqual(self.call('node/save', pending, status=409)['kind'], 'declined')
                self.assertEqual(ask.call_args.args[2]['name'], owner)
                self.assertEqual(ask.call_args.args[2]['changes'][0]['name'], stage['name'])
            self.assertEqual(self.call('node/open', dict(selected=selected, stage=stage))['source'], original)
            with patch.object(browser.handoff, 'decide', return_value=True) as ask:
                result = self.call('node/save', pending)
                self.assertEqual(result['doc']['name'], selected)
                self.assertEqual(result['stage'], stage)
                self.assertFalse(result['changed'])
                self.assertEqual(self.call('node/save', pending, status=409)['kind'], 'changed')
                ask.assert_called_once()
        self.assertFalse((self.home.presets/'wrong.py').exists())

    def test_unnamed_studio_opens_on_gallery_and_old_canvas_keeps_one_name(self):
        self.server.name = self.server.browser.selected = self.server.browser.canvas = None
        self.assertIsNone(self.call('gallery')['selected'])
        doc = self.call('chain')
        self.assertEqual(doc['name'], 'parent')
        self.home.select_preset('empty')
        self.assertEqual(self.call('chain')['name'], 'parent')
        with patch.object(browser.handoff, 'decide', return_value=True) as ask:
            result = self.call('node/save', dict(stage=None, source=nodes.STARTER, name='mine.py',
                                                original='', revision=doc['revision']))
            self.assertEqual(result['stage'], dict(type='preset', name='mine.py'))
            self.assertEqual(ask.call_args.args[2]['op'], 'create-script')
        with self.server.browser.sample('ongoing'):
            self.assertEqual(self.call('node/try', dict(source=nodes.STARTER, sample='test'),
                                       status=409)['kind'], 'busy')
