"""The reports count a wake phrase as `hear/wake` finds it."""
import unittest
from pathlib import Path

from gruve.bench.converse.wake.report_speech import count_phrase

PHRASES = Path(__file__).parents[3] / 'hear/wake/phrases.tsv'
NAMES = {'computer': 'Computer', 'number one': 'NumberOne'}


class CountTest(unittest.TestCase):
    def test_as_the_check_finds_them(self):
        rows = [line.split('\t') for line in PHRASES.read_text().splitlines() if not line.startswith('#')]
        self.assertGreater(len(rows), 20)
        for phrase, times, text in rows:
            with self.subTest(text=text):
                self.assertEqual(count_phrase(text, NAMES[phrase]), int(times))


if __name__ == '__main__':
    unittest.main()
