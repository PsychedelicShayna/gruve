"""Exercise the real pipe and process lifecycle with a headless desktop substitute."""
from pathlib import Path
import subprocess
import tempfile
from threading import Event
import unittest
from unittest.mock import patch

from . import handoff
from ...core.menu_window import auxiliary_pids
from ...service.pipeline import Home

DESKTOP = r"""
import os, runpy, sys, time, types
from gruve.apps import controls
from gruve.core.menu_window import auxiliary_pids

def review(home, runtime, proposal):
    assert str(os.getpid()) in auxiliary_pids(runtime)
    assert proposal['source'] == 'private text' * 90000
    assert not any('private text' in arg for arg in sys.argv[1:])
    if proposal['op'] == 'wrong':
        print('approved')
        return True
    if proposal['op'] == 'slow':
        time.sleep(.35)
    if proposal['op'] == 'crash':
        raise RuntimeError('unexpected close')
    return proposal['op'] != 'cancel'

def open_page(home, runtime, proposal, ready):
    if proposal['page'] == 'no-window':
        return
    assert str(os.getpid()) in auxiliary_pids(runtime)
    assert proposal['page'] == 'keys'
    ready()
    for _ in range(400):
        if (home.root/'close').exists():
            break
        time.sleep(.01)

controls.web_review = types.SimpleNamespace(review=review, open_page=open_page)
runpy.run_module('gruve.apps.filter_studio.handoff', run_name='__main__')
"""


class HandoffTests(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(root)
        self.runtime = root/'run'
        self.closing = Event()
        launch = subprocess.Popen
        self.children = []

        def substitute(command, **options):
            self.assertEqual(command[1:], ['-BP', '-m', 'gruve.apps.filter_studio.handoff'])
            self.assertNotIn('private text', repr(options))
            proc = launch([command[0], '-BP', '-c', DESKTOP], **options)
            self.children.append(proc)
            return proc

        self.enterContext(patch.object(handoff, 'find_spec', return_value=True))
        self.enterContext(patch.object(handoff.subprocess, 'Popen', side_effect=substitute))

    def ask(self, op, **data):
        proposal = dict(op=op, **data) if data else dict(op=op, source='private text' * 90000)
        return handoff.decide(self.home, self.runtime, proposal, self.closing)

    def test_only_an_unambiguous_reply_to_the_proposal_counts(self):
        self.assertTrue(self.ask('slow'))
        self.assertFalse(self.ask('cancel'))
        self.assertFalse(self.ask('wrong'))
        with self.assertRaises(handoff.Declined):
            self.ask('crash')
        self.assertEqual(auxiliary_pids(self.runtime), set())

    def test_open_is_independent_of_the_browser_but_only_after_the_window_is_ready(self):
        with self.assertRaises(handoff.Declined):
            self.ask('open', page='no-window')
        self.assertTrue(self.ask('open', page='keys'))
        visitor = self.children[-1]
        try:
            self.closing.set()
            self.assertIsNone(visitor.poll())
            self.assertIn(str(visitor.pid), auxiliary_pids(self.runtime))
            with self.assertRaises(handoff.Declined):
                self.ask('open', page='keys')
            self.assertEqual(len(self.children), 2)
        finally:
            (self.home.root/'close').touch()
            self.assertEqual(visitor.wait(timeout=5), 0)
        self.assertEqual(auxiliary_pids(self.runtime), set())
