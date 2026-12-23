import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch
from bnuuy_voice.__main__ import Controller


class IndicatorTests(unittest.TestCase):
    def test_indicator_never_calls_local_command(self):
        controller = Controller.__new__(Controller)
        controller.choice = 'local:af_aoede'
        controller.worker = None
        controller.error = None
        with patch('bnuuy_voice.__main__.local_command', side_effect=AssertionError('local subprocess forbidden')):
            self.assertEqual(controller.handle({'command': 'indicator'}), {
                'choice': 'local:af_aoede', 'xai_phase': None, 'error': None,
            })

    def test_phase_follows_atomic_wav_publication_and_reaped_worker(self):
        with tempfile.TemporaryDirectory() as directory:
            controller = Controller.__new__(Controller)
            controller.choice = 'xai:kepler'
            controller.job = Path(directory)
            controller.worker = Mock()
            controller.worker.poll.return_value = None
            controller.error = None
            controller.local = Mock(side_effect=AssertionError('indicator must not spawn local CLI'))
            self.assertEqual(controller.handle({'command': 'indicator'})['xai_phase'], 'synthesizing')
            (controller.job / '.speech.wav.partial').touch()
            self.assertEqual(controller.handle({'command': 'indicator'})['xai_phase'], 'synthesizing')
            (controller.job / 'speech.wav').touch()
            self.assertEqual(controller.handle({'command': 'indicator'})['xai_phase'], 'playing')
            controller.worker.poll.return_value = 1
            controller.worker.returncode = 1
            (controller.job / 'worker.log').write_text('synthesis failed')
            result = controller.handle({'command': 'indicator'})
            self.assertIsNone(result['xai_phase'])
            self.assertEqual(result['error'], 'synthesis failed')
            self.assertEqual(result['choice'], 'xai:kepler')
            controller.local.assert_not_called()
