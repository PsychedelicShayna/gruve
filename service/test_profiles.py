"""List, inspect, create, duplicate and switch post-processors by name, in a disposable profile."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import choices, native, profiles, settings
from .pipeline import Home
from ..post import library, studio
from ..shape.filters import chain, source_files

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
        self.assertEqual((made["kind"], made["live_editing"]["mode"]), ("steps", "apply"))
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

    def test_live_editing_on_the_active_graph(self):
        self.call("create", name="Journal")
        self.call("use", name="Journal")
        with self.assertRaisesRegex(ValueError, "allow_luna.*OpenAI"):
            self.call("live_editing", mode="apply")
        self.assertIsNone(self.home.resolve().luna)
        reply = self.call("live_editing", mode="apply", allow_luna=True)
        self.assertEqual((reply["name"], reply["active"], reply["changed"]), ("Journal", True, True))
        self.assertEqual((reply["kind"], reply["providers"], reply["models"]), ("graph", ["OpenAI"], ["openai gpt-6-luna"]))
        self.assertIn("goes to OpenAI", reply["sends"])
        self.assertNotIn("next", reply)
        plan = self.home.resolve()  # Refuses a selection without approval.
        self.assertEqual((plan.preset, plan.luna.mode, len(plan.stages)), ("Journal", "apply", 2))
        link = self.home.active_preset.lstat().st_ino
        # An option alone keeps the mode, and sending more needs approval too.
        with self.assertRaisesRegex(ValueError, "last result from this window"):
            self.call("live_editing", context=True)
        self.call("live_editing", context=True, repairs=True, allow_luna=True)
        wanted = dict(mode="apply", repairs=True, context=True)
        status = native.dispatch(dict(action="status"), self.home, self.runtime, self.state)
        self.assertEqual((status["live_editing"], status["post_processor_kind"]), (wanted, "graph"))
        listed = native.dispatch(dict(action="settings"), self.home, self.runtime, self.state)["settings"]
        self.assertEqual(listed["live_editing"]["value"], wanted)
        self.assertEqual(listed["live_editing"]["allowed"]["mode"], ["off", "preview", "apply"])
        self.assertTrue(self.home.resolve().luna.context)
        self.assertEqual(self.home.active_preset.lstat().st_ino, link)
        self.assertFalse(self.call("live_editing", mode="apply")["changed"])
        self.assertEqual(self.call("live_editing", mode="off")["live_editing"], dict(mode="off"))
        self.assertEqual(len(self.home.resolve().stages), 1)
        self.assertFalse(chain.has_manifest(self.home.presets / "Journal"))

    def test_live_editing_stays_with_a_copy_and_a_new_name(self):
        self.call("create", name="Journal")
        reply = self.call("live_editing", name="journal", mode="preview", repairs=True, allow_luna=True)
        self.assertIn("not active", reply["next"])
        made = self.call("duplicate", name="Journal", new_name="Copy")
        self.assertEqual(made["live_editing"], dict(mode="preview", repairs=True, context=False))
        old = self.home.presets / "Journal"
        library.move(self.home, old, self.home.presets / "Diary", source_files.identity(old.lstat()))
        self.assertEqual(self.call("show", name="Diary")["live_editing"], made["live_editing"])
        with self.assertRaisesRegex(ValueError, "allow_luna"):
            self.call("use", name="Diary")
        self.call("use", name="Diary", allow_luna=True)
        self.assertTrue(self.home.resolve().separate_preview)

    def test_luna_with_no_cleaner(self):
        self.assertRaisesRegex(ValueError, "already off", self.call, "live_editing", mode="off")
        with self.assertRaisesRegex(ValueError, "allow_luna"):
            self.call("live_editing", name="none", mode="apply")
        self.assertFalse((self.home.presets / "Luna direct").exists())
        self.call("use", name="cleanup-haiku")
        made = self.call("live_editing", name="none", mode="apply", allow_luna=True)
        self.assertEqual((made["name"], made["active"], len(made["steps"])), ("Luna direct", False, 1))
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.call("use", name="Luna direct", allow_luna=True)
        self.assertEqual([stage.mode for stage in self.home.resolve().stages], ["apply"])
        again = self.call("live_editing", name="none", mode="apply", allow_luna=True)
        self.assertEqual((again["name"], again["changed"]), ("Luna direct", False))
        chain.save(self.home, "Luna direct", chain.load(self.home, "Luna direct")["revision"], [dict(type="trim")])
        with self.assertRaisesRegex(ValueError, "more than live editing"):
            self.call("live_editing", name="none", mode="apply", allow_luna=True)

    def test_live_editing_before_scripts_and_steps(self):
        self.script("Loud")
        self.steps("Tidy", dict(type="trim"), dict(type="lower"))
        for name in ("Loud", "Tidy", "cleanup-haiku"):
            with self.subTest(name):
                before = self.call("show", name=name)["steps"]
                reply = self.call("live_editing", name=name, mode="apply", allow_luna=True)
                self.assertEqual(reply["steps"][1:], before)
                self.assertEqual(self.call("live_editing", name=name, mode="off")["steps"], before)
        with self.assertRaisesRegex(ValueError, "Choose the mode"):
            self.call("live_editing", name="Tidy", repairs=True, allow_luna=True)
        for bad in (dict(mode="on"), dict(mode="apply", context="yes"), dict(mode="off", context=True)):
            with self.subTest(bad), self.assertRaises(ValueError):
                self.call("live_editing", name="Tidy", allow_luna=True, **bad)
        with self.assertRaisesRegex(ValueError, "gruve_profile"):
            native.dispatch(dict(action="set", changes=dict(live_editing="off")), self.home, self.runtime, self.state)

    def test_a_selection_without_approval_is_reported(self):
        self.call("create", name="Journal")
        self.call("live_editing", name="Journal", mode="apply", allow_luna=True)
        self.home.active_preset.symlink_to("presets/Journal")  # By hand, or by an older bar.
        status = native.dispatch(dict(action="status"), self.home, self.runtime, self.state)
        self.assertTrue(status["live_editing"]["needs_approval"])
        self.assertIn("without approval", self.call("live_editing", mode="apply", allow_luna=True)["next"])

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

    def test_a_name_that_is_still_selected_is_not_reused(self):
        """Its files are gone, but a new one of that name would be active without a call to use."""
        for name, make in (("Ghost", dict(action="create", name="Ghost")),
                           ("Ghost", dict(action="duplicate", name="cleanup-haiku", new_name="Ghost")),
                           ("Ghost/later", dict(action="create", name="Ghost")),
                           ("Luna direct", dict(action="live_editing", name="none", mode="apply", allow_luna=True))):
            self.home.active_preset.unlink(missing_ok=True)
            self.home.active_preset.symlink_to(f"presets/{name}")
            with self.subTest(make), self.assertRaisesRegex(ValueError, "still selected"):
                self.call(**make)
            self.assertFalse((self.home.presets / name.split("/")[0]).exists())
        self.call("use", name="none")
        self.assertFalse(self.call("create", name="Ghost")["active"])

    def test_code_that_can_contact_others_is_not_called_silent(self):
        made = self.call("create", name="Journal")
        file = next(Path(f) for f in made["files"] if f.endswith("edit.py"))
        plain = file.read_text()
        for line in ("import urllib.request", "from http import client", "import os\nos.system('true')", "from . import other",
                     "from os import popen", "import asyncio\nasyncio.open_connection", "__import__('socket')"):
            file.write_text(f"{line}\n{plain}")
            with self.subTest(line):
                shown = self.call("show", name="Journal")
                self.assertEqual(shown["providers"], ["unknown"])
                self.assertIn("may contact others", shown["note"])
                row = next(row for row in self.call("list")["profiles"] if row["name"] == "Journal")
                self.assertEqual(row["providers"], ["unknown"])
        file.write_text(f"import asyncio, os.path, re\n{plain}")
        self.assertEqual(self.call("show", name="Journal")["providers"], [])

    def test_open_shows_the_named_profile_in_studio(self):
        self.call("create", name="Journal")
        with patch.object(native, "menu", return_value={}) as menu:
            self.call("open", name="journal")
        menu.assert_called_once_with(self.runtime, "studio", "Journal")

    def test_models_are_read_from_source_without_running_it(self):
        source = ("from gruve.post import endpoints, judges\nraise SystemExit\n"
                  'endpoints.OPENAI_RESPONSES.send(chat, model="a")\nendpoints.CODEX_RESPONSES.send(chat, model=choose())\n'
                  'judges.ask(endpoints.OPENROUTER_DECISIONS, "q?", text, model="typesafe/jev-1.16")\n')
        self.assertEqual(profiles.model_names(source), {"openai a", "openrouter typesafe/jev-1.16"})
        self.assertEqual(profiles.model_names(studio.NEW_MODEL), {"openai gpt-6-luna"})
        self.assertEqual(profiles.model_names(studio.STARTER), set())


if __name__ == "__main__":
    unittest.main()
