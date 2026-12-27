import http.client
import json
import tempfile
import threading
import unittest
from contextlib import closing
from pathlib import Path
from unittest.mock import patch

from . import manage, studio
from ...shape.filters import chain
from ...shape.filters.library import rename_filter
from ...service.pipeline import Home


class StudioTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Home(Path(temp.name))
        self.target = self.home.presets / 'voice'
        self.target.mkdir(parents=True)
        self.single = self.home.presets / 'cleanup'
        self.single.write_text('#!/bin/sh\ncat\n')
        self.single.chmod(0o700)

    def test_only_authorized_revision_can_change_the_selected_filter(self):
        with studio.Studio(self.home, 'voice') as server:
            thread = threading.Thread(target=server.serve_forever, args=(0.01,))
            thread.start()
            try:
                def request(body=None, **headers):
                    conn = http.client.HTTPConnection(server.host, timeout=3)
                    with closing(conn):
                        conn.request('GET' if body is None else 'POST', '/api/chain',
                                     json.dumps(body) if body is not None else None,
                                     {'Content-Type': 'application/json', **headers})
                        response = conn.getresponse()
                        return response.status, json.loads(response.read())

                auth = {'X-Studio-Token': server.token}
                self.assertEqual(request()[0], 403)
                status, doc = request(**auth)
                self.assertEqual(status, 200)
                draft = {'revision': doc['revision'], 'stages': [{'type': 'upper'}]}
                self.assertEqual(request(draft, Origin='https://elsewhere.invalid', **auth)[0], 403)
                self.assertEqual(request(draft, Host='elsewhere.invalid', **auth)[0], 403)
                self.assertEqual(request(dict(draft, name='cleanup'), **auth)[0], 400)
                luna = dict(type='luna', mode='apply', repairs=False, context=True)
                self.assertEqual(request(dict(draft, stages=[luna]), **auth)[0], 400)
                self.assertFalse(chain.manifest(self.target).exists())
                self.assertEqual(request(draft, **auth)[0], 200)
                self.assertEqual(request(dict(draft, stages=[]), **auth)[0], 400)
                self.assertEqual(chain.load(self.home, 'voice')['stages'], draft['stages'])
                doc = chain.save(self.home, 'voice', chain.load(self.home, 'voice')['revision'], [luna])
                self.assertEqual(request(dict(revision=doc['revision'], stages=[luna, {'type':'trim'}]), **auth)[0], 200)
                self.assertIsNone(self.home.preset())
            finally:
                server.shutdown()
                thread.join()

    def test_single_executable_keeps_routing_on_rename_and_removes_it_on_delete(self):
        doc = chain.load(self.home, 'cleanup')
        chain.save(self.home, 'cleanup', doc['revision'], [{'type': 'trim'}, *doc['stages']])
        self.home.select_preset('cleanup')
        rename_filter(self.home, self.single, 'tidy')
        renamed = self.home.presets / 'tidy'
        self.assertEqual(self.home.preset(), 'tidy')
        self.assertEqual(chain.load(self.home, 'tidy')['stages'],
                         [{'type': 'trim'}, {'type': 'file', 'name': 'tidy'}])
        self.assertFalse(chain.manifest(self.single).exists())
        sidecar = chain.manifest(renamed)
        with patch.object(manage.menu, 'choose', return_value=1):
            manage._delete(self.home, renamed)
        self.assertFalse(sidecar.exists())
        self.assertIsNone(self.home.preset())

    def test_filter_used_by_the_active_one_counts_as_active(self):
        doc = chain.load(self.home, 'voice')
        chain.save(self.home, 'voice', doc['revision'], [{'type': 'preset', 'name': 'cleanup'}])
        self.assertFalse(chain.load(self.home, 'cleanup')['active'])
        self.home.select_preset('voice')
        self.assertTrue(chain.load(self.home, 'cleanup')['active'])

    def test_referenced_filter_cannot_be_removed_or_renamed(self):
        doc = chain.load(self.home, 'voice')
        chain.save(self.home, 'voice', doc['revision'], [{'type': 'preset', 'name': 'cleanup'}])
        with self.assertRaises(ValueError):
            rename_filter(self.home, self.single, 'tidy')
        with patch.object(manage.menu, 'choose', return_value=1), self.assertRaises(ValueError):
            manage._delete(self.home, self.single)
        self.assertTrue(self.single.exists())
