"""Synthetic migration fixtures. Never use a real credential, microphone or user folder."""
import fcntl
import os
import stat
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from .migrate import migrate
from .pipeline import Home
from ..core import paths, signin
from ..core.signin import keys


class MigrationTests(unittest.TestCase):
    def setUp(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.dict(os.environ, {f"XDG_{name}": str(base / name)
            for name in ("CONFIG_HOME", "DATA_HOME", "STATE_HOME", "RUNTIME_DIR")}))
        self.old = paths.config_home() / paths.DICTATION
        self.data = paths.data_home() / paths.DICTATION
        self.state = paths.state_home() / paths.DICTATION
        self.config = paths.config_home() / "gruve"
        for path in (self.old, self.data, self.state, self.config / "converse", paths.data_home() / "gruve",
                     paths.state_home() / "gruve/dictation"):
            path.mkdir(mode=0o700, parents=True)
        (self.config / "converse/test.toml").write_text("trial")
        (paths.data_home() / "gruve/canvas.json").write_text("canvas")
        (self.data / ".env").write_text("OLD=test")
        (self.data / ".env").chmod(0o644)
        (self.state / "selection.json").write_text("selection")
        (self.old / "config.toml").write_text("settings")
        (self.old / "presets/test").mkdir(parents=True)
        (self.old / "presets/test/.chain.json").write_text(
            '{"version":1,"stages":[{"type":"luna","mode":"apply","context":false,"repairs":false}]}')
        Home(self.old).select_preset("test")
        keys._store("anthropic", b"synthetic")
        with signin.locked_store() as auth:
            signin.save(auth, {"test": "first"})

    def test_migration_preserves_live_paths_selection_consent_and_rotation(self):
        old_selection = (self.old / "active-preset").lstat()
        old_lock = (self.data / "auth.lock").stat()
        (self.old / "keys/unknown.b64").touch(mode=0o600)
        self.assertEqual(len(migrate()), 3)
        self.assertFalse(self.old.is_symlink())
        self.assertEqual(len(migrate(apply=True)), 3)
        self.assertEqual(migrate(apply=True), ["GRUVE folders are already in use."])
        for old, new in ((self.old, self.config), (self.data, paths.data_home() / "gruve"),
                         (self.state, paths.state_home() / "gruve/dictation")):
            self.assertTrue(old.is_symlink())
            self.assertTrue(old.samefile(new))
            self.assertEqual(stat.S_IMODE(new.stat().st_mode), 0o700)
        self.assertEqual(paths.settings_folder(), self.config)
        self.assertEqual(stat.S_IMODE((paths.data_folder() / ".env").stat().st_mode), 0o600)
        self.assertEqual((paths.state_folder() / "selection.json").read_text(), "selection")
        self.assertEqual((self.config / "converse/test.toml").read_text(), "trial")
        self.assertEqual((paths.data_folder() / "canvas.json").read_text(), "canvas")
        self.assertTrue((self.config / "keys/unknown.b64").is_file())
        self.assertEqual(keys.load_key("anthropic"), "synthetic")
        keys._store("anthropic", b"rotated")
        self.assertEqual((self.old / "keys/anthropic.b64").read_bytes(), keys._encode(b"rotated"))
        self.assertEqual(old_selection.st_ctime_ns, (self.config / "active-preset").lstat().st_ctime_ns)
        self.assertEqual(Home(self.config).resolve().luna.mode, "apply")
        self.assertTrue(os.path.samestat(old_lock, (paths.data_folder() / "auth.lock").stat()))
        with signin.locked_store() as auth:
            self.assertEqual(signin.load(auth), {"test": "first"})
            signin.save(auth, {"test": "rotated"})
        self.assertEqual(signin.load(self.data / "auth.json"), {"test": "rotated"})
        Home(self.old).select_preset(None)
        self.assertIsNone(Home(self.config).preset())

    def test_preflight_stops_on_conflict_even_in_last_folder(self):
        there = paths.state_home() / "gruve/dictation/selection.json"
        there.write_text("unrelated")
        with self.assertRaisesRegex(ValueError, "Both folders"):
            migrate(apply=True)
        self.assertFalse(self.old.is_symlink())
        self.assertEqual(there.read_text(), "unrelated")
        self.assertEqual((self.state / "selection.json").read_text(), "selection")

    def test_never_merge_two_key_stores_or_follow_links(self):
        (self.config / "keys").mkdir(mode=0o700)
        with self.assertRaisesRegex(ValueError, "Both folders"):
            migrate(apply=True)
        (self.config / "keys").rmdir()
        (self.old / "keys/alias").symlink_to("anthropic.b64")
        with self.assertRaisesRegex(ValueError, "user-owned"):
            migrate(apply=True)
        self.assertFalse(self.old.is_symlink())

    def test_permissions_checked_before_any_move(self):
        (self.old / "keys/anthropic.b64").chmod(0o644)
        with self.assertRaisesRegex(ValueError, "permissions"):
            migrate(apply=True)
        self.assertFalse(self.old.is_symlink())

    def test_refresh_or_recording_lock_stops_entire_migration(self):
        controller = paths.runtime_folder(paths.DICTATION) / "controller.lock"
        controller.parent.mkdir(parents=True)
        for file in (self.data / "refresh-worker.lock", self.data / "auth.lock", controller):
            file.touch(mode=0o600)
            with self.subTest(file=file), file.open() as busy:
                fcntl.flock(busy, fcntl.LOCK_EX)
                with self.assertRaisesRegex(ValueError, "in use"):
                    migrate(apply=True)
                self.assertFalse(self.old.is_symlink())
        self.assertEqual(len(migrate(apply=True)), 3)

    def test_resume_if_interrupted_between_rename_and_compatibility_link(self):
        with patch.object(Path, "symlink_to", side_effect=OSError("interrupted")), self.assertRaises(OSError):
            migrate(apply=True)
        self.assertEqual(keys.load_key("anthropic"), "synthetic")
        self.assertEqual(len(migrate(apply=True)), 3)
        self.assertTrue(self.old.samefile(self.config))
        self.assertTrue(Home(self.config).resolve().luna)

    def test_partial_installation_and_enrollment_after_rollback(self):
        other = self.data.with_name("unused")
        self.data.rename(other)
        self.state.rename(self.state.with_name("unused"))
        migrate(apply=True)
        self.assertTrue(self.data.is_symlink())
        self.assertTrue(self.state.is_symlink())
        with signin.locked_store() as auth:
            signin.save(auth, {"new": "xai"})
        # The old client creates its directory and lock before checking.
        self.data.mkdir(mode=0o700, parents=True, exist_ok=True)
        (self.data / "auth.lock").touch(mode=0o600)
        self.assertEqual(signin.load(self.data / "auth.json"), {"new": "xai"})
        self.assertEqual(paths.data_folder(), paths.data_home() / "gruve")
        (self.state / "selection.json").write_text("after rollback")
        self.assertEqual((paths.state_folder() / "selection.json").read_text(), "after rollback")

    def test_terminal_daemon_on_custom_runtime(self):
        runtime = self.old.parent / "alternate"
        runtime.mkdir(mode=0o700)
        controller = runtime / "controller.lock"
        controller.touch()
        controller.chmod(0o644)
        with controller.open() as busy:
            fcntl.flock(busy, fcntl.LOCK_EX)
            with self.assertRaisesRegex(ValueError, "in use"):
                migrate(apply=True, runtime=runtime)
        self.assertEqual(len(migrate(apply=True, runtime=runtime)), 3)

    def test_linked_xdg_home_after_a_restart(self):
        alias = self.old.parent.with_name("alias")
        alias.symlink_to(self.old.parent)
        with patch.dict(os.environ, {"XDG_CONFIG_HOME": str(alias)}):
            self.assertEqual(len(migrate(apply=True)), 3)
            self.assertEqual(migrate(apply=True), ["GRUVE folders are already in use."])
            self.assertEqual(keys.load_key("anthropic"), "synthetic")

    def test_preexisting_personal_symlink_is_never_discarded(self):
        actual = self.old.with_name("personal")
        self.old.rename(actual)
        self.old.symlink_to(actual)
        self.assertEqual(keys.load_key("anthropic"), "synthetic")
        with self.assertRaisesRegex(ValueError, "compatibility link"):
            migrate(apply=True)
        self.assertTrue(self.old.samefile(actual))

    def test_fresh_keys_are_not_hidden_by_a_legacy_lock_directory(self):
        self.old.rename(self.old.with_name("first"))
        keys._store("anthropic", b"new")
        self.old.mkdir()
        self.assertEqual(keys.load_key("anthropic"), "new")
        (self.old / "presets").mkdir()
        with self.assertRaisesRegex(ValueError, "Dictation files in both"):
            paths.check_installation()

    def test_existing_destination_locks_are_reused(self):
        current = paths.data_home() / "gruve"
        for name in ("auth.lock", "auth.json"):
            (self.data / name).rename(current / name)
        (current / "refresh-worker.lock").touch(mode=0o600)
        lock = current / "auth.lock"
        inode = lock.stat()
        with lock.open() as busy:
            fcntl.flock(busy, fcntl.LOCK_EX)
            with self.assertRaisesRegex(ValueError, "in use"):
                migrate(apply=True)
        self.assertFalse((self.data / "auth.lock").exists())
        self.assertEqual(len(migrate(apply=True)), 3)
        self.assertTrue(os.path.samestat(inode, lock.stat()))
        self.assertEqual(signin.load(self.data / "auth.json"), {"test": "first"})

    def test_direct_credentials_refuse_two_different_stores(self):
        (self.config / "keys").mkdir(mode=0o700)
        original = (self.old / "keys/anthropic.b64").read_bytes()
        with self.assertRaises(RuntimeError):
            keys.load_key("anthropic")
        with self.assertRaisesRegex(ValueError, "Dictation files in both"):
            keys._store("anthropic", b"changed")
        self.assertEqual((self.old / "keys/anthropic.b64").read_bytes(), original)
        self.assertFalse((self.config / "keys/anthropic.b64").exists())
        (paths.data_home() / "gruve/auth.json").touch(mode=0o600)
        with self.assertRaisesRegex(ValueError, "Dictation files in both"):
            with signin.locked_store():
                self.fail("must not open either store")

    def test_control_socket_stays_reachable_with_ambiguous_settings_and_state(self):
        from . import __main__ as cli
        (self.config / "keys").mkdir(mode=0o700)
        (paths.state_home() / "gruve/dictation/selection.json").touch()
        for command in ("status", "stop", "toggle", "cancel", "shutdown"):
            with self.subTest(command=command), patch("sys.argv", ["gruve", command]), \
                    patch.object(cli, "request", return_value={}) as request, patch("builtins.print"):
                self.assertEqual(cli.main(), 0)
                self.assertEqual(request.call_args.args[1]["command"], command)
        with patch("sys.argv", ["gruve", "daemon"]), patch("builtins.print"):
            self.assertEqual(cli.main(), 1)

    def test_ambiguous_runtime_requires_an_explicit_folder(self):
        with patch.dict(os.environ, XDG_RUNTIME_DIR=""):
            with self.assertRaisesRegex(ValueError, "runtime"):
                migrate(apply=True)
            self.assertEqual(len(migrate(apply=True, runtime=self.old.parent / "runtime")), 3)

    def test_move_failure_returns_existing_gruve_files(self):
        with patch("os.rename", side_effect=OSError("disk full")), self.assertRaises(OSError):
            migrate(apply=True)
        self.assertEqual((self.config / "converse/test.toml").read_text(), "trial")
        self.assertEqual(keys.load_key("anthropic"), "synthetic")
        self.assertEqual(len(migrate(apply=True)), 3)
