"""A review covers the exact files and consent the recorder will use."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from . import choices
from .pipeline import Execution, Home, Pipeline
from .test_pipeline import script
from ..shape.filters import chain
from ..shape.filters.stages import Luna, Transform


class ChoicesTest(TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Home(Path(temp.name))
        self.home.ensure()
        self.home.select_preset(None)
        self.path = script(self.home.presets/'clean'/'10-cleanup.py', 'print("ok")')
        self.prompt = self.path.with_name('system-prompt.md')
        self.prompt.write_text('test instructions')

    def change(self, name, **options):
        return choices.command(self.home, choices.review(self.home, name, 'type'), **options)

    def test_review_covers_local_prompt_and_delivery(self):
        request = self.change('clean')
        self.assertNotIn('test instructions', repr(request))
        self.prompt.write_text('revised')
        with self.assertRaisesRegex(ValueError, 'changed'):
            choices.apply(self.home, request)
        request = self.change('clean')
        script(self.home.inputs/'type', 'sys.exit(1)')
        with self.assertRaisesRegex(ValueError, 'changed'):
            choices.apply(self.home, request)
        self.assertIsNone(self.home.preset())
        self.assertEqual(self.home.input_method(), 'ctrl-shift-v')

    def test_approval_failure_restores_both_pointers(self):
        doc = chain.load(self.home, 'clean')
        chain.save(self.home, 'clean', doc['revision'], [
            dict(type='luna', mode='preview', repairs=False, context=False)])
        with self.assertRaisesRegex(ValueError, 'OpenAI'):
            choices.apply(self.home, self.change('clean'))
        with patch.object(self.home, 'approve_luna', side_effect=OSError('disk full')):
            with self.assertRaisesRegex(OSError, 'disk full'):
                choices.apply(self.home, self.change('clean', allow_luna=True))
        self.assertIsNone(self.home.preset())
        self.assertEqual(self.home.input_method(), 'ctrl-shift-v')
        result = choices.offline(self.home, self.change('clean', allow_luna=True))
        self.assertEqual(result['applied'], 'next')
        self.assertEqual(self.home.resolve().luna.mode, 'preview')

    def test_aliases_keep_their_name_and_unreviewed_commands_are_refused(self):
        (self.home.inputs/'redirect').symlink_to(self.home.inputs/'type')
        choice = choices.review(self.home, 'clean', 'redirect')
        choices.apply(self.home, choices.command(self.home, choice))
        self.assertEqual(self.home.input_method(), 'redirect')
        self.assertEqual(self.home.resolve().delivery_name, 'redirect')
        self.home.select_input('ctrl-shift-v')
        script(self.home.presets/'command.action', 'print("never")')
        with self.assertRaisesRegex(ValueError, 'final action'):
            choices.apply(self.home, self.change('command.action'))
        choices.apply(self.home, self.change('command.action', allow_action=True))
        self.assertEqual(self.home.input_method(), 'ctrl-shift-v')
        action = self.home.resolve()
        ordinary = Pipeline(None, (), action.input_method)
        self.assertTrue(Execution(action).reason(ordinary))
        self.assertTrue(Execution(ordinary).reason(action))

    def test_shutdown_during_review_cannot_commit_defaults(self):
        request = self.change('clean')
        with self.assertRaisesRegex(RuntimeError, 'shutting down'):
            choices.apply(self.home, request, cancelled=lambda: True)
        self.assertIsNone(self.home.preset())
        self.assertEqual(self.home.input_method(), 'ctrl-shift-v')

    def test_offline_path_refuses_in_flight_and_wrong_profile(self):
        request = self.change('clean')
        with chain.scripts_in_use(self.home), self.assertRaises(ValueError):
            choices.offline(self.home, request)
        with self.assertRaisesRegex(ValueError, 'folders'):
            choices.apply(self.home, {**request, 'root': str(self.home.inputs)})
        self.assertIsNone(self.home.preset())

    def test_live_phase_is_frozen_but_a_delivery_can_change_until_sending(self):
        base = self.home.resolve()
        live = Pipeline('live', (Luna('apply', False, False),), base.input_method)
        run = Execution(base)
        self.assertFalse(run.reason(live))
        run.start_live()
        self.assertIn('live', run.reason(live))
        run.ready = True
        self.assertTrue(run.reason(Pipeline('late', (Transform('upper'),), base.input_method)))
        new = Pipeline(None, (), self.home.inputs/'type')
        self.assertFalse(run.reason(new))
        run.delivering = True
        self.assertTrue(run.reason(new))
