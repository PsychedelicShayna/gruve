import unittest
from unittest.mock import patch

from . import stuck


class StuckTest(unittest.TestCase):
    def run_until_stuck(self, progress):
        with patch.object(stuck.time, 'monotonic', side_effect=range(10_000)):
            watch = stuck.Watch()  # At second 0.
            for second in range(1, 10_000):
                if reason := watch.stuck(progress(second)):
                    return second, reason

    def test_a_listener_without_progress_is_stuck_after_15_seconds(self):
        self.assertEqual(self.run_until_stuck(lambda second: 'same'), (16, 'made no progress for 15 s after Stop'))

    def test_progress_starts_the_wait_again(self):
        self.assertEqual(self.run_until_stuck(lambda second: min(second, 40))[0], 55)

    def test_a_listener_that_works_forever_is_ended_after_ten_minutes(self):
        self.assertEqual(self.run_until_stuck(lambda second: second), (600, 'was still not finished 600 s after Stop'))


if __name__ == '__main__':
    unittest.main()
