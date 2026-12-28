"""The visible Number One profile name must not change how either launcher reads its settings."""
import os
from pathlib import Path
import runpy
import tempfile
import tomllib
import unittest
from unittest.mock import patch

INSTALLER = Path(__file__).resolve().parent / "tools/install-trial"


class TrialProfiles(unittest.TestCase):
    def test_label_keeps_the_existing_table_name_and_preserves_both_profiles_on_upgrade(self):
        prepare = runpy.run_path(str(INSTALLER))["prepare_settings"]
        config = Path(self.enterContext(tempfile.TemporaryDirectory()))
        regular = config / "gruve/config.toml"
        regular.parent.mkdir()
        original = (
            '[converse]\nenabled = false\nmodel = "example/regular"\n'
            'voice_model = "/tmp/ä.wav"\nscout_model = "example/lookup"\n'
            'scout_model_at = "localhost:1234"\npause_media = false\n'
        ).encode("utf-8")
        regular.write_bytes(original)
        prepare(config)
        self.assertEqual(regular.read_bytes(), original)
        trial = config / "gruve/converse/codex.toml"
        text = trial.read_text(encoding="utf-8")
        self.assertIn("Number One · Codex trial", text)
        data = tomllib.loads(text)
        self.assertEqual(list(data), ["converse"])
        self.assertEqual(data["converse"]["voice_model"], "/tmp/ä.wav")
        self.assertEqual(data["converse"]["scout_model"], "example/lookup")
        self.assertIs(data["converse"]["pause_media"], False)
        self.assertIs(data["converse"]["enabled"], True)
        self.assertEqual(data["converse"]["scout_model_at"], "localhost:1234")
        self.assertEqual(data["converse"]["model"], "openai-codex/gpt-6.3-astra")
        self.assertTrue(data["converse"]["wake_words"])
        edited = b'[converse]\nmodel = "example/custom"\n'
        trial.write_bytes(edited)
        prepare(config)
        self.assertEqual(trial.read_bytes(), edited)
        self.assertEqual(regular.read_bytes(), original)

    def test_failed_conversion_leaves_no_file_and_a_retry_copies_the_preference(self):
        prepare = runpy.run_path(str(INSTALLER))["prepare_settings"]
        config = Path(self.enterContext(tempfile.TemporaryDirectory()))
        regular = config / "gruve/config.toml"
        regular.parent.mkdir()
        regular.write_bytes(b'[converse]\nvoice_model = 2026-01-01\n')
        trial = config / "gruve/converse/codex.toml"
        with self.assertRaises(TypeError):
            prepare(config)
        self.assertFalse(trial.exists())
        regular.write_bytes(b'[converse]\nvoice_model = "second"\n')
        prepare(config)
        self.assertEqual(tomllib.loads(trial.read_text("utf-8"))["converse"]["voice_model"], "second")
        self.assertEqual(trial.stat().st_mode & 0o777, 0o600)

    def test_concurrent_profile_edit_wins_and_temporary_name_is_removed(self):
        prepare = runpy.run_path(str(INSTALLER))["prepare_settings"]
        config = Path(self.enterContext(tempfile.TemporaryDirectory()))
        trial = config / "gruve/converse/codex.toml"
        original = b'[converse]\nmodel = "example/concurrent"\n'
        link = os.link

        def write_first(staged, path):
            trial.write_bytes(original)
            link(staged, path)

        with patch.object(os, "link", side_effect=write_first):
            prepare(config)
        self.assertEqual(trial.read_bytes(), original)
        self.assertEqual(list(trial.parent.iterdir()), [trial])

    def test_publication_failure_cleans_up_and_does_not_mark_the_trial_installed(self):
        prepare = runpy.run_path(str(INSTALLER))["prepare_settings"]
        config = Path(self.enterContext(tempfile.TemporaryDirectory()))
        with patch.object(os, "link", side_effect=OSError("no space")):
            with self.assertRaises(OSError):
                prepare(config)
        self.assertEqual(list((config / "gruve/converse").iterdir()), [])
