"""The visible Number One profile name must not change how either launcher reads its settings."""
from pathlib import Path
import runpy
import tempfile
import tomllib
import unittest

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
