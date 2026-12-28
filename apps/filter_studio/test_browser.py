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
        self.assertEqual(self.call('node/save', {}, status=409)['kind'], 'native')
        chain = self.call('chain')
        self.assertEqual(self.call('chain', dict(revision=chain['revision'], stages=[]), status=409)['kind'],
                         'native')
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
