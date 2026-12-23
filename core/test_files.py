import tempfile
import unittest
from pathlib import Path

from .files import save


class SaveTest(unittest.TestCase):
    def test_a_file_is_private_and_replaced_whole(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)/'new'/'state.json'
            for text in ('one', 'zwei – ü'):
                save(path, text)
                self.assertEqual(path.read_text(encoding='utf-8'), text)
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            path.chmod(0o644)
            with self.assertRaises(UnicodeEncodeError):
                save(path, 'cut off \ud800')
            self.assertEqual(path.read_text(encoding='utf-8'), 'zwei – ü')
            save(path, 'three')
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            self.assertEqual([entry.name for entry in path.parent.iterdir()], ['state.json'])


if __name__ == '__main__':
    unittest.main()
