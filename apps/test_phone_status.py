import json
import subprocess
import unittest
from unittest.mock import patch

from . import phone_status


class PhoneTest(unittest.TestCase):
    LINE = 'voiceportald: peer=192.0.2.7:5 frames=1500 bytes=2880000 dropped=0 late=0 rejected={} output=ready'

    def test_says_which_way_the_audio_goes(self):
        self.assertEqual(phone_status.phone(self.LINE.format(0), 5), 'sending audio to this PC')
        self.assertEqual(phone_status.phone(self.LINE.format(100), 5), phone_status.SENDING)
        self.assertEqual(phone_status.phone(self.LINE.format(1500), 5), phone_status.MIXED)
        self.assertEqual(phone_status.phone(self.LINE.format(0), 90), phone_status.QUIET)
        self.assertIsNone(phone_status.phone('voiceportald: listening on [::]:47225', 5))

    def test_counts_accepted_audio_even_when_there_is_no_reader(self):
        self.assertEqual(phone_status.phone('frames=0 rejected=0 no_consumer_frames=1501 output=no_consumer', 10),
                         'sending audio, no app listening')
        self.assertEqual(phone_status.phone('frames=0 dropped=2', 45), phone_status.BUSY)
        self.assertEqual(phone_status.phone('frames=0 rejected=700', 0), phone_status.REJECTED)
        self.assertEqual(phone_status.phone('frames=0 late=3', 0), phone_status.QUIET)
        self.assertEqual(phone_status.phone('frames=0 no_consumer_frames=1', 46), phone_status.QUIET)
        self.assertIsNone(phone_status.phone('no_consumer_frames=999', 10))

    def test_uses_the_last_report_of_each_receiver_and_skips_unrelated_lines(self):
        def entry(unit, age, message):
            return json.dumps({'_SYSTEMD_USER_UNIT': unit, '__REALTIME_TIMESTAMP': str((100 - age) * 1000000),
                               'MESSAGE': message})
        main, extra = phone_status.RECEIVERS[0], phone_status.RECEIVERS[-1]
        reports = [entry(main, 35, 'frames=10'), entry(main, 5, 'frames=0 rejected=600'),
                   entry(extra, 31, 'frames=0 no_consumer_frames=200'), entry(extra, 1, 'stream from a phone'),
                   entry('another.service', 1, 'frames=999'), entry(extra, -10, 'frames=80'),
                   'broken', '[]', '{}', entry(extra, 3, [42])]
        self.assertEqual(phone_status.phone_reports(reports, 100), phone_status.IDLE)
        self.assertEqual(phone_status.phone_reports(reversed(reports), 100), phone_status.IDLE)
        self.assertEqual(phone_status.phone_reports(reports[:2], 100), phone_status.REJECTED)
        reports.extend([entry(main, 1, self.LINE.format(1500)), entry(extra, 1, self.LINE.format(0))])
        self.assertEqual(phone_status.phone_reports(reports, 100), phone_status.MIXED)
        self.assertEqual(phone_status.phone_reports([], 100), phone_status.QUIET)

    def test_one_bounded_query_and_journal_failure_is_not_a_phone_failure(self):
        with patch.object(phone_status.subprocess, 'run', side_effect=subprocess.TimeoutExpired('journalctl', 2)) as run:
            self.assertEqual(phone_status.status(), 'unknown')
            run.assert_called_once()
            for unit in phone_status.RECEIVERS:
                self.assertIn(unit, run.call_args.args[0])
