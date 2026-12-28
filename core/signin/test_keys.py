"""Exercise private imports and rotation without reading any real credentials."""
import base64
import contextlib
import io
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from . import keys
from ..paths import command_line


def encoded(raw):
    return base64.b64encode(base64.b64encode(raw))


class KeyTests(unittest.TestCase):
    def setUp(self):
        temp = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(patch.dict(os.environ, {"XDG_CONFIG_HOME": temp}))
        self.run_token = self.enterContext(patch.object(subprocess, "run"))
        self.run_token.return_value = subprocess.CompletedProcess([], 0, b"synthetic-old\n")
        self.directory = Path(temp) / "gruve/keys"
        self.path = self.directory / "soniox.b64"

    def invoke(self, status=0, provider="soniox"):
        stdout, stderr = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            self.assertEqual(keys.main([provider]), status)
        self.assertEqual(stdout.getvalue(), "")
        if status == 1:
            self.assertEqual(stderr.getvalue(),
                             f"{provider} key unavailable; run {command_line('gruve.core.signin.keys')} {provider}\n")
        elif status == 0:
            self.assertEqual(stderr.getvalue(), "")
        return stderr.getvalue()

    def test_private_entry_is_direct_and_errors_never_echo_input(self):
        keys.set_key("anthropic", "synthetic-original")
        for provider, value in (("../bad", "synthetic-store"), ("anthropic", "synthetic-line\n"),
                                ("anthropic", "synthetic-★")):
            with self.assertRaises(ValueError) as caught:
                keys.set_key(provider, value)
            self.assertNotIn("synthetic", str(caught.exception))
        with patch.object(keys, "_store", side_effect=OSError("synthetic-message")):
            with self.assertRaises(ValueError) as caught:
                keys.set_key("anthropic", "synthetic-rotate")
            self.assertNotIn("synthetic", str(caught.exception))
        self.assertEqual(keys.availability()["anthropic"], "stored")
        self.assertEqual(keys.load_key("anthropic"), "synthetic-original")
        self.run_token.assert_not_called()

    def test_import_private_files_and_rotate_independently(self):
        for provider in ("assemblyai", "soniox", "elevenlabs", "openai", "openrouter"):
            self.invoke(provider=provider)
            self.run_token.assert_called_once_with(
                ["npi-nightly", "token", provider], stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60, check=True,
            )
            self.run_token.reset_mock()
            path = self.directory / f"{provider}.b64"
            self.assertEqual(stat.S_IMODE(self.directory.stat().st_mode), 0o700)
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
            self.assertEqual(path.read_bytes(), encoded(b"synthetic-old"))
            self.assertEqual(keys.load_key(provider), "synthetic-old")
            self.run_token.assert_not_called()
        with self.path.open("rb") as old:
            self.run_token.return_value.stdout = b"synthetic-new+/=\r\n"
            self.invoke()
            self.assertEqual(old.read(), encoded(b"synthetic-old"))
        self.assertEqual(keys.load_key("soniox"), "synthetic-new+/=")
        self.assertEqual(keys.load_key("assemblyai"), "synthetic-old")

    def test_proxy_import_uses_only_explicit_input_and_keeps_prior_on_failure(self):
        with patch.object(keys.sys, "stdin", io.TextIOWrapper(io.BytesIO(b"private\n"))):
            self.invoke(provider="neoproxy")
        for bad in (b"", b"other\nambiguous\n"):
            with patch.object(keys.sys, "stdin", io.TextIOWrapper(io.BytesIO(bad))):
                self.invoke(1, "neoproxy")
        self.assertEqual(keys.load_key("neoproxy"), "private")
        self.run_token.assert_not_called()

    def test_direct_keys_never_contact_a_harness(self):
        for provider in keys._PROVIDERS:
            with patch.object(keys.sys, "stdin", io.TextIOWrapper(io.BytesIO(b"from-pipe\n"))):
                self.assertEqual(keys.main(["--direct", provider]), 0)
            self.assertEqual(keys.load_key(provider), "from-pipe")
        for provider in ("anthropic", "fish"):
            with patch.object(keys.sys, "stdin", io.TextIOWrapper(io.BytesIO(b"replaced\n"))):
                self.invoke(provider=provider)
            self.assertEqual(keys.load_key(provider), "replaced")
        self.run_token.assert_not_called()

    def test_status_shows_no_values_and_does_not_import_keys(self):
        self.assertEqual(set(keys.availability().values()), {"not set"})
        self.assertFalse(self.directory.exists())
        keys._store("anthropic", b"synthetic")
        self.path.write_bytes(b"unreadable")
        statuses = keys.availability()
        self.assertEqual(statuses["anthropic"], "stored")
        self.assertEqual(statuses["soniox"], "unavailable")
        self.assertEqual(statuses["openai"], "not set")
        self.assertNotIn("synthetic", str(statuses))
        self.run_token.assert_not_called()

    def test_unknown_provider_never_runs_command_or_echoes_argument(self):
        self.assertNotIn("synthetic-secret", self.invoke(2, "../synthetic-secret"))
        with self.assertRaises(RuntimeError):
            keys.load_key("../synthetic-secret")
        self.run_token.assert_not_called()
        self.assertFalse(self.directory.exists())

    def test_bad_output_never_replaces_previous_key(self):
        self.invoke()
        for output in (b"", b"\n", b" secret", b"secret ", b"secret\tvalue", b"secret\n\n",
                       b"secret\nsecond\n", b"secret\x00", b"secret\x7f", b"\xff", b'"secret"',
                       b'{"token":"secret"}', b'["secret"]'):
            with self.subTest(output=output):
                self.run_token.return_value.stdout = output
                self.invoke(1)
                self.assertEqual(keys.load_key("soniox"), "synthetic-old")

    def test_failed_command_or_publish_preserves_prior_copy(self):
        self.invoke()
        self.run_token.return_value.stdout = b"synthetic-secret"
        with patch.object(keys.os, "replace", side_effect=OSError("synthetic-secret")):
            self.invoke(1)
        for error in (FileNotFoundError("synthetic-secret"),
                      subprocess.CalledProcessError(1, "command", output=b"synthetic-secret"),
                      subprocess.TimeoutExpired("command", 60, output=b"synthetic-secret")):
            self.run_token.side_effect = error
            self.invoke(1)
        self.assertEqual(keys.load_key("soniox"), "synthetic-old")
        self.assertEqual(list(self.directory.iterdir()), [self.path])

    def assert_unavailable(self):
        with self.assertRaises(RuntimeError) as error:
            keys.load_key("soniox")
        self.assertEqual(str(error.exception),
                         f"soniox key unavailable; run {command_line('gruve.core.signin.keys')} soniox")

    def test_missing_and_malformed_files_fail_closed(self):
        self.assert_unavailable()
        self.assertFalse(self.directory.exists())
        self.invoke()
        for invalid in (b"", b"?", encoded(b"secret") + b"\n", base64.b64encode(b"?"),
                        encoded(b"two words"), encoded(b"secret\n"), encoded(b"\xff")):
            self.path.write_bytes(invalid)
            self.assert_unavailable()
        self.run_token.assert_called_once()

    def test_reject_insecure_directory_and_directory_symlink(self):
        self.invoke()
        self.directory.chmod(0o750)
        self.assert_unavailable()
        self.invoke(1)
        self.directory.chmod(0o700)
        original = self.directory.rename(self.directory.with_name("original"))
        self.directory.symlink_to(original, target_is_directory=True)
        self.assert_unavailable()
        self.invoke(1)

    def test_reject_wrong_owner(self):
        self.invoke()
        with patch.object(keys.os, "getuid", return_value=os.getuid() + 1):
            self.assert_unavailable()
            self.invoke(1)
        with patch.object(keys.os, "getuid", side_effect=[os.getuid(), os.getuid() + 1]):
            self.assert_unavailable()

    def test_directory_in_place_of_key_does_not_leak_descriptors(self):
        self.invoke()
        self.path.unlink()
        self.path.mkdir()
        before = len(os.listdir("/proc/self/fd"))
        self.assert_unavailable()
        self.assertEqual(len(os.listdir("/proc/self/fd")), before)

    def test_reject_insecure_file_symlink_and_fifo(self):
        self.invoke()
        self.path.chmod(0o640)
        self.assert_unavailable()
        self.path.chmod(0o600)
        target = self.path.rename(self.directory / "private")
        self.path.symlink_to(target)
        self.assert_unavailable()
        self.path.unlink()
        os.mkfifo(self.path, 0o600)
        self.assert_unavailable()


if __name__ == "__main__":
    unittest.main()
