import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from . import paths


class PathsTest(unittest.TestCase):
    def test_folders_with_the_variable_set_empty_and_unset(self):
        for find, variable, default in (
                (paths.config_home, "XDG_CONFIG_HOME", ".config"), (paths.data_home, "XDG_DATA_HOME", ".local/share"),
                (paths.state_home, "XDG_STATE_HOME", ".local/state"), (paths.cache_home, "XDG_CACHE_HOME", ".cache")):
            with self.subTest(variable):
                for value, expected in (("/else", "/else"), ("", f"/me/{default}"), (None, f"/me/{default}")):
                    values = {"HOME": "/me"} if value is None else {"HOME": "/me", variable: value}
                    with patch.dict(os.environ, values, clear=True):
                        self.assertEqual(find(), Path(expected))

    def test_sockets(self):
        with patch.dict(os.environ, {"XDG_RUNTIME_DIR": "/run/me"}):
            self.assertEqual(paths.runtime_folder("part"), Path("/run/me/part"))
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(paths.runtime_folder("part"), Path(f"/tmp/part-{os.getuid()}/part"))

    def test_the_listener_can_have_a_folder_of_its_own(self):
        with patch.dict(os.environ, {"HOME": "/me", "EVA_EARS_HOME": "~/ears"}, clear=True):
            self.assertEqual(paths.listener_settings(), Path("/me/ears/eva-ears.toml"))
        with patch.dict(os.environ, {"HOME": "/me"}, clear=True):
            self.assertEqual(paths.listener_socket(), Path("/me/.local/share/eva-ears/eva-ears.sock"))

    def test_the_listener_uses_its_own_settings_until_there_is_a_file(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, EVA_EARS_HOME=folder):
            other = Path(folder, "other.toml")
            self.assertEqual(paths.listener_options(), [])
            self.assertEqual(paths.listener_options(other), ["--config", str(other)])  # So that a typing mistake is noticed.
            paths.listener_settings().touch()
            self.assertEqual(paths.listener_options(), ["--config", str(paths.listener_settings())])

    def test_a_command_in_a_message_can_be_pasted(self):
        with patch.object(paths, "PACKAGE", "/my code/python"):
            self.assertEqual(paths.command_line("gruve.part"), "PYTHONPATH='/my code/python' python3 -m gruve.part")

    def test_programs_we_start_import_this_package_and_nothing_from_their_folder(self):
        with patch.dict(os.environ, {"PYTHONPATH": os.pathsep.join(["/other", "", ".", "below", paths.PACKAGE])}):
            self.assertEqual(paths.python_path(), os.pathsep.join([paths.PACKAGE, "/other"]))
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(paths.python_path(), paths.PACKAGE)


if __name__ == "__main__":
    unittest.main()
