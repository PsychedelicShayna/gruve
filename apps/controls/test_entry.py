"""Keep the picker and browser editor usable on systems with no Qt runtime."""
from pathlib import Path
from unittest import TestCase
from unittest.mock import patch

from ...service.__main__ import main


class EntryTests(TestCase):
    def invoke(self, *args):
        with patch("sys.argv", ["gruve", "--config", "/tmp/example/gruve.toml", "--runtime", "/tmp/ctrl", *args]):
            self.assertEqual(main(), 0)

    def test_fallback_and_classic_configure(self):
        with patch("gruve.apps.controls.find_spec", return_value=None), \
                patch("gruve.apps.bar.picker.configure") as choose:
            for command in ("menu", "configure"):
                self.invoke(command)
                self.invoke(command, "--classic")
            self.assertEqual(choose.call_count, 4)
            home, root = choose.call_args.args
            self.assertEqual(home.root, Path("/tmp/example"))
            self.assertEqual(root, Path("/tmp/ctrl"))

    def test_classic_management_and_python_gallery(self):
        with patch("gruve.apps.filter_studio.manage.manage") as choose:
            self.invoke("filters", "--classic")
            choose.assert_called_once()
        with patch("gruve.apps.filter_studio.studio.open_editor") as studio:
            self.invoke("studio", "--python", "--", "-example")
            self.assertEqual(studio.call_args.args[1], "-example")
            self.assertTrue(studio.call_args.kwargs["python_node"])
