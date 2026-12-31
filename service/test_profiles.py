"""List, inspect, create, duplicate and switch post-processors by name, in a disposable profile."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import choices, native, profiles, settings
from .pipeline import Home
from ..post import studio
from ..shape.filters import chain

SCRIPT = "#!/bin/sh\ntr a-z A-Z\n"


class Profiles(unittest.TestCase):
    def setUp(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(base / "gruve")
        self.home.ensure()
        self.home.select_input("ctrl-v")
        self.runtime, self.state = base / "runtime", base / "state/selection.json"
        self.applied = []
        self.enterContext(patch.object(native, "voice", return_value={"status": {"live": None}}))
        self.enterContext(patch.object(settings, "ask", side_effect=self.recorder))

    def recorder(self, runtime, request, service, **options):
        if service != "GRUVE recorder":
            raise ConnectionRefusedError("Not running.")
        if request["command"] == "engines":
            return {"engines": ["segments-assemblyai"], "engine": "segments-assemblyai"}
        if request["command"] == "apply-pipeline":
            self.applied.append(request)
            choices.apply(self.home, request)
            return {"applied": "next", "reason": "Saved."}
        return {"engine": "segments-assemblyai", "state": "idle"}

    def call(self, action, **data):
        return native.dispatch(dict(action="profile_" + action, **data), self.home, self.runtime, self.state)

    def steps(self, name, *stages):
        (self.home.presets / name).mkdir()
        chain.save(self.home, name, chain.load(self.home, name)["revision"], list(stages))

    def script(self, name):
        folder = self.home.presets / name
        folder.mkdir()
        (folder / "10-upper").write_text(SCRIPT)
        (folder / "10-upper").chmod(0o700)

    def test_a_created_profile_is_saved_but_not_active(self):
        self.home.select_preset("cleanup-haiku")
        made = self.call("create", name="Journal")
        self.assertEqual((made["name"], made["kind"], made["active"], made["saved"]), ("Journal", "graph", False, True))
        self.assertEqual((made["providers"], made["models"]), ([], []))
        self.assertTrue(all(Path(file).is_file() for file in made["files"]))
        self.assertEqual({Path(file).parent for file in made["files"]}, {self.home.presets / "Journal"})
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(self.applied, [])

    def test_a_race_names_both_models_and_what_they_contact(self):
        made = self.call("create", name="First reply", race=True)
        self.assertEqual(made["models"], ["anthropic claude-haiku-5-5", "openai gpt-6-luna"])
        self.assertEqual(made["providers"], ["Anthropic", "OpenAI"])
        self.assertEqual(len(made["files"]), 4)
        self.assertIsNone(self.home.preset())

    def test_duplicate_the_current_graph(self):
        self.call("create", name="Race", race=True)
        self.call("use", name="race")
        made = self.call("duplicate", new_name="Race two")
        self.assertEqual((made["copied_from"], made["name"], made["active"]), ("Race", "Race two", False))
        self.assertEqual(made["models"], self.call("show")["models"])
        self.assertEqual(self.home.preset(), "Race")
        self.assertFalse(set(made["files"]) & set(self.call("show", name="current")["files"]))

    def test_duplicate_steps_and_programs_as_they_are(self):
        self.steps("Tidy", dict(type="luna", mode="apply", repairs=True, context=False), dict(type="trim"))
        self.script("Loud")
        made = self.call("duplicate", name="tidy", new_name="Tidy two")
        self.assertEqual((made["kind"], made["live_editing"]), ("steps", "apply"))
        self.assertEqual(chain.load(self.home, "Tidy two")["stages"], chain.load(self.home, "Tidy")["stages"])
        made = self.call("duplicate", name="Loud", new_name="Loud two")
        self.assertEqual(made["kind"], "scripts")
        self.assertEqual(made["providers"], ["unknown"])
        self.assertIn("programs of its own", made["note"])
        self.assertEqual((self.home.presets / "Loud two/10-upper").read_text(), SCRIPT)

    def test_duplicate_a_script_with_its_prompt(self):
        made = self.call("duplicate", name="cleanup-haiku", new_name="Mine")
        self.assertEqual((made["kind"], made["providers"]), ("graph", ["Anthropic"]))
        self.assertTrue(any(file.endswith(".md") for file in made["files"]))

    def test_list_marks_the_active_one(self):
        self.home.select_preset("cleanup-haiku")
        self.steps("Tidy", dict(type="trim"))
        reply = self.call("list")
        self.assertEqual(reply["active"], "cleanup-haiku")
        self.assertEqual([row["name"] for row in reply["profiles"]], self.home.processor_names())
        self.assertEqual([row["name"] for row in reply["profiles"] if row["active"]], ["cleanup-haiku"])
        self.assertNotIn(str(self.home.root), str(reply))

    def test_a_broken_profile_is_listed_with_its_problem(self):
        self.call("create", name="Broken")
        for file in self.call("show", name="Broken")["files"]:
            if file.endswith("edit.py"):
                Path(file).write_text("def process(:\n")
        row = next(row for row in self.call("list")["profiles"] if row["name"] == "Broken")
        self.assertIn("edit.py, line 1", row["problem"])
        self.assertIn("edit.py, line 1", self.call("show", name="Broken")["problem"])
        with self.assertRaises(ValueError):
            self.call("use", name="Broken")
        with self.assertRaises(ValueError):
            self.call("duplicate", name="Broken", new_name="Broken two")
        self.assertFalse((self.home.presets / "Broken two").exists())

    def test_use_switches_and_reports_the_new_state(self):
        reply = self.call("use", name="Cleanup Haiku")
        self.assertEqual((reply["post_processor"], reply["changed"]), ("cleanup-haiku", ["post_processor"]))
        self.assertEqual(self.call("use", name="none")["post_processor"], "none")
        with self.assertRaisesRegex(ValueError, "Say which"):
            self.call("use")
        with self.assertRaisesRegex(ValueError, "Choose from"):
            self.call("use", name="../outside")

    def test_luna_and_commands_need_her_approval(self):
        self.steps("Live", dict(type="luna", mode="apply", repairs=True, context=False))
        with self.assertRaisesRegex(ValueError, "allow_luna.*OpenAI"):
            self.call("use", name="Live")
        self.assertEqual(self.applied, [])
        self.assertEqual(self.call("use", name="Live", allow_luna=True)["live_editing"]["mode"], "apply")

    def test_names_that_cannot_be_used(self):
        self.call("create", name="Journal")
        for name in ("Journal", "current", "None", "", None, "../up", ".hidden", 7):
            with self.subTest(name), self.assertRaises((ValueError, FileExistsError)):
                self.call("create", name=name)
        with self.assertRaisesRegex(ValueError, "No post-processor is active"):
            self.call("show")
        with self.assertRaises(ValueError):
            self.call("create", name="Later", race="yes")
        self.assertFalse((self.home.presets / "Later").exists())
        with self.assertRaises(ValueError):
            self.call("erase", name="Journal")

    def test_open_shows_the_named_profile_in_studio(self):
        self.call("create", name="Journal")
        with patch.object(native, "menu", return_value={}) as menu:
            self.call("open", name="journal")
        menu.assert_called_once_with(self.runtime, "studio", "Journal")

    def test_models_are_read_from_source_without_running_it(self):
        source = "from gruve.post import DecisionModel, LUNA, Model\nraise SystemExit\n"
        self.assertEqual(profiles.model_names(source + 'Model("openai", name="a")\nDecisionModel(choose(), "b")\nLUNA\n'),
                         {"openai a", "openai gpt-6-luna"})
        self.assertEqual(profiles.model_names(studio.STARTER), set())


if __name__ == "__main__":
    unittest.main()
