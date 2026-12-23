"""Installed filters still import three modules by the name they had before GRUVE. Remove this with core/python/bnuuy_stt.py."""
import subprocess
import sys
import unittest

from .paths import PACKAGE


class OldNamesTest(unittest.TestCase):
    def test_an_installed_filter_finds_its_modules(self):
        script = ("from bnuuy_stt import decisions, inference; from bnuuy_stt.vim_filter import main; "
                  "import gruve.shape.decisions as new; assert decisions is new; assert callable(main)")
        subprocess.run([sys.executable, "-c", script], env={"PYTHONPATH": PACKAGE}, check=True, timeout=30)


if __name__ == "__main__":
    unittest.main()
