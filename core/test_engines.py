"""The Rust status bar has its own copy of the labels, until both can read one list."""
import re
import unittest
from pathlib import Path

from .engines import ENGINE_LABELS

VIEW = Path(__file__).resolve().parents[1] / 'apps/bar/src/view.rs'


class LabelsTest(unittest.TestCase):
    def test_the_status_bar_names_every_engine_the_same(self):
        labels = VIEW.read_text().partition('fn engine_label')[2].partition('custom =>')[0]
        shown = dict(re.findall(r'"([^"]+)" => "([^"]+)"', labels))
        self.assertEqual(shown, ENGINE_LABELS)


if __name__ == '__main__':
    unittest.main()
