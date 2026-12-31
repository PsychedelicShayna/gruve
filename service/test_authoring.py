"""Draft and save post-processors from a description, through the real authoring backend.

Only the model's reply is made up. No provider is asked and no written code is run.
"""

import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import authoring, choices, native, profiles, settings
from .pipeline import Home
from ..post import author, studio, syntax
from ..post.files import ENTRY
from ..shape.filters import chain


def graph(*nodes, when=None):
    """Nodes in a row, or side by side with `when`."""
    lines, names, last = ["said = source()"], [], "said"
    for number, file in enumerate(nodes):
        names.append(f"n{number}")
        lines.append(f'{names[-1]} = node("{file}", {"said" if when else last})')
        last = names[-1]
    end = f'{", ".join(names)}, when="{when}"' if when else last
    return syntax.HEADER + "\n".join(lines) + f"\ndeliver = paste({end})\nprocess = graph()\n" + syntax.FOOTER


def asks(endpoint, model):
    return ("from gruve.post import Conversation, Transcript, endpoints, prompt\n\n\n"
            "async def process(said: Transcript) -> Transcript:\n"
            '    chat = Conversation(system=prompt("clean.md"))\n    chat.append_user(said.text or "")\n'
            f'    reply = await endpoints.{endpoint}.send(chat, model="{model}")\n'
            "    return said.with_text(reply.text)\n")


class Authoring(unittest.TestCase):
    def setUp(self):
        base = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(base / "gruve")
        self.home.ensure()
        self.home.select_input("ctrl-v")
        self.root = self.home.presets
        self.runtime, self.state = base / "runtime", base / "state/selection.json"
        self.drafts = base / "state/post-processor-drafts"
        self.enterContext(patch.object(native, "voice", return_value={"status": {"live": None}}))
        self.enterContext(patch.object(settings, "ask", side_effect=self.recorder))
        self.book = studio.make_processor(self.home, "Book").path.parent
        self.reply, self.asked, self.meanwhile = {}, [], lambda: None
        self.enterContext(patch.object(author, "ask", self.ask))

    async def ask(self, model, payload, *, instructions):
        self.asked.append((model, json.loads(payload)))
        self.meanwhile()
        return json.dumps(dict(summary="Done as asked.", files=self.reply))

    def recorder(self, runtime, request, service, **options):
        if service != "GRUVE recorder":
            raise ConnectionRefusedError("Not running.")
        if request["command"] == "engines":
            return {"engines": ["segments-assemblyai"], "engine": "segments-assemblyai"}
        if request["command"] == "apply-pipeline":
            choices.apply(self.home, request)
            return {"applied": "next", "reason": "Saved."}
        return {"engine": "segments-assemblyai", "state": "idle"}

    def call(self, action, **data):
        return native.dispatch(dict(action="profile_" + action, **data), self.home, self.runtime, self.state)

    def library(self):
        return {str(p.relative_to(self.root)): p.read_bytes() for p in self.root.rglob("*") if p.is_file()}

    def refused(self, message, action="draft", **data):
        before, active = self.library(), self.home.preset()
        with self.assertRaisesRegex((ValueError, FileExistsError), message):
            self.call(action, **data)
        self.assertEqual((self.library(), self.home.preset()), (before, active))
        self.assertFalse(list(self.drafts.glob("*")))

    def test_duplicate_the_current_one_and_use_haiku(self):
        self.reply = {"Polish/main.graph.py": graph("edit.py"), "Polish/edit.py": asks("OPENAI_RESPONSES", "gpt-6-luna"), "Polish/clean.md": "Fix it.\n"}
        self.call("draft", new_name="Polish", request="Correct spelling with Luna.")
        self.call("use", name="Polish")
        before = self.library()
        self.reply = {"Fast/main.graph.py": graph("edit.py"), "Fast/edit.py": asks("ANTHROPIC_MESSAGES", "claude-haiku-5-5"), "Fast/clean.md": "Fix it.\n"}
        made = self.call("draft", new_name="Fast", based_on="current", request="Use Haiku instead.")
        self.assertEqual((made["name"], made["kind"], made["saved"], made["active"]), ("Fast", "graph", True, False))
        self.assertEqual((made["providers"], made["models"]), (["Anthropic"], ["anthropic claude-haiku-5-5"]))
        self.assertEqual(made["written"], sorted(str(self.root / "Fast" / n) for n in ("clean.md", "edit.py", ENTRY)))
        self.assertEqual(made["sent"]["to"], "OpenAI")
        self.assertEqual(sorted(made["sent"]["files"]), sorted(f"Polish/{n}" for n in ("clean.md", "edit.py", ENTRY)))
        self.assertNotIn("shares", made)
        self.assertIn("Call use", made["next"])
        self.assertIn("did not run it", made["note"])
        self.assertEqual(self.home.preset(), "Polish")
        self.assertEqual({k: v for k, v in self.library().items() if k in before}, before)
        self.assertFalse(self.drafts.exists())
        writer, body = self.asked[-1]
        self.assertEqual(writer, author.LUNA)
        self.assertIn('"Fast"', body["request"])
        self.assertTrue(body["request"].endswith("Use Haiku instead."))
        self.assertEqual(self.call("use", name="Fast")["post_processor"], "Fast")

    def test_turn_the_current_one_into_a_race_without_changing_it_before_save(self):
        self.call("use", name="Book")
        before = self.library()
        self.reply = {"Book/main.graph.py": graph("luna.py", "haiku.py", when="race"), "Book/luna.py": asks("OPENAI_RESPONSES", "gpt-6-luna"),
                      "Book/haiku.py": asks("ANTHROPIC_MESSAGES", "claude-haiku-5-5"), "Book/clean.md": "Fix it.\n"}
        made = self.call("draft", request="Paste whichever of Luna and Haiku replies first.", writer="Haiku")
        self.assertEqual(self.library(), before)
        self.assertEqual((made["name"], made["saved"], made["active"], made["affects"]), ("Book", False, True, ["Book"]))
        self.assertEqual(made["providers"], ["Anthropic", "OpenAI"])
        self.assertEqual(made["sent"]["to"], "Anthropic")
        self.assertEqual({Path(row["file"]).name: row["new"] for row in made["changes"]},
                         {ENTRY: False, "luna.py": True, "haiku.py": True, "clean.md": True})
        self.assertIn('when="race"', made["diff"])
        file, = self.drafts.iterdir()
        self.assertEqual(file.stem, made["draft"])
        self.assertEqual((file.stat().st_mode & 0o777, self.drafts.stat().st_mode & 0o777), (0o600, 0o700))
        saved = self.call("save", draft=made["draft"])
        self.assertEqual(saved["written"], sorted(row["file"] for row in made["changes"]))
        self.assertEqual((saved["models"], saved["saved"]), (made["models"], True))
        self.assertIn("next recording", saved["warning"])
        self.assertEqual((self.book / ENTRY).stat().st_mode & 0o777, 0o700)
        self.assertFalse(list(self.drafts.iterdir()))
        self.assertEqual(self.home.preset(), "Book")
        with self.assertRaisesRegex(ValueError, "no such draft"):
            self.call("save", draft=made["draft"])

    def test_a_draft_is_refused_when_a_file_its_writer_saw_has_changed(self):
        self.reply = {"Book/edit.py": studio.NEW_FUNCTION}
        made = self.call("draft", name="book", request="Only strip.")
        with (self.book / ENTRY).open("a") as file:  # Not a file that the draft would write.
            file.write("# mine\n")
        before = self.library()
        with self.assertRaisesRegex(ValueError, "changed after this draft"):
            self.call("save", draft=made["draft"])
        self.assertEqual(self.library(), before)

    def test_a_new_file_that_exists_by_now_is_not_overwritten(self):
        self.reply = {"Book/main.graph.py": graph("edit.py", "more.py"), "Book/more.py": studio.STARTER}
        made = self.call("draft", name="Book", request="Add a step.")
        (self.book / "more.py").write_text("mine")
        with self.assertRaisesRegex(ValueError, "changed after this draft"):
            self.call("save", draft=made["draft"])
        self.assertEqual((self.book / "more.py").read_text(), "mine")

    def test_a_refused_proposal_writes_nothing(self):
        self.reply = {"Book/edit.py": "def process(:\n"}
        self.refused("nothing was written.*line 1", name="Book", request="Break it.")
        self.reply = {"Other/main.graph.py": graph("edit.py"), "Other/edit.py": "def process(:\n"}
        self.refused("nothing was written.*line 1", new_name="Other", request="Break it.")

    def test_a_reply_has_to_keep_to_what_was_asked(self):
        other = {"Other/main.graph.py": graph("edit.py"), "Other/edit.py": studio.STARTER}
        self.reply = other
        self.refused("Use new_name", name="Book", request="Change it.")
        self.refused("new folder Wanted", new_name="Wanted", request="Make it.")
        self.reply = other | {"Book/edit.py": studio.NEW_FUNCTION}
        self.refused("new folder Other", new_name="Other", based_on="Book", request="Make it.")

    def test_a_change_while_the_model_writes_is_noticed(self):
        self.reply = {"Book/edit.py": studio.NEW_FUNCTION}
        self.meanwhile = lambda: (self.book / "edit.py").write_text("# mine\n" + studio.STARTER)
        with self.assertRaisesRegex(ValueError, "nothing was written.*changed"):
            self.call("draft", name="Book", request="Only strip.")
        self.assertTrue((self.book / "edit.py").read_text().startswith("# mine"))
        self.assertFalse(self.drafts.exists())

    def test_a_question_is_passed_on_without_a_draft(self):
        before = self.library()
        for data in (dict(name="Book"), dict(new_name="Other")):
            made = self.call("draft", request="What does it do?", **data)
            self.assertEqual((made["saved"], made["summary"]), (False, "Done as asked."))
            self.assertNotIn("draft", made)
        self.assertEqual(self.library(), before)
        self.assertFalse(self.drafts.exists())

    def test_what_is_written_is_never_run(self):
        sentinel = self.home.root / "ran"
        code = f"from pathlib import Path\nPath({str(sentinel)!r}).touch()\n" + studio.STARTER
        self.reply = {"Book/edit.py": code}
        self.call("save", draft=self.call("draft", name="Book", request="Touch a file.")["draft"])
        self.reply = {"Other/main.graph.py": graph("edit.py"), "Other/edit.py": code}
        self.call("draft", new_name="Other", request="Touch a file.")
        self.call("use", name="Other")
        self.assertFalse(sentinel.exists())

    def test_a_shared_file_names_everything_that_uses_it(self):
        self.reply = {"Notes/main.graph.py": graph("../Book/edit.py")}
        made = self.call("draft", new_name="Notes", based_on="Book", request="Share the function.")
        self.assertEqual(made["shares"], [str(self.book / "edit.py")])
        self.call("use", name="Book")
        self.reply = {"Book/edit.py": studio.NEW_FUNCTION}
        made = self.call("draft", name="Notes", request="Only strip.")
        self.assertIn("Book/edit.py", made["sent"]["files"])
        self.assertEqual((made["active"], made["affects"]), (False, ["Book", "Notes"]))
        self.assertIn("Book is active", made["warning"])  # Before anything is saved.
        self.assertIn("Book is active", self.call("save", draft=made["draft"])["warning"])

    def test_a_broken_one_can_be_repaired(self):
        (self.book / "edit.py").write_text("def process(:\n")
        self.assertIn("problem", self.call("show", name="Book"))
        self.reply = {"Book/edit.py": studio.STARTER}
        made = self.call("draft", name="Book", request="Repair it.")
        self.assertNotIn("problem", self.call("save", draft=made["draft"]))

    def test_luna_live_editing_goes_along_and_still_needs_approval(self):
        self.call("live_editing", name="Book", mode="apply", allow_luna=True)
        self.reply = {"Copy/main.graph.py": graph("edit.py"), "Copy/edit.py": studio.NEW_FUNCTION}
        made = self.call("draft", new_name="Copy", based_on="Book", request="Only strip.")
        self.assertEqual(made["live_editing"]["mode"], "apply")
        with self.assertRaisesRegex(ValueError, "allow_luna"):
            self.call("use", name="Copy")
        self.reply = {"Book/edit.py": studio.NEW_FUNCTION}
        made = self.call("draft", name="Book", request="Only strip.")
        self.assertEqual(made["providers"], ["OpenAI"])
        self.assertEqual(self.call("save", draft=made["draft"])["live_editing"]["mode"], "apply")

    def test_a_script_can_be_the_start_and_steps_can_not(self):
        self.reply = {"Mine/main.graph.py": graph("edit.py"), "Mine/edit.py": asks("ANTHROPIC_MESSAGES", "claude-haiku-5-5"), "Mine/clean.md": "Fix it.\n"}
        made = self.call("draft", new_name="Mine", based_on="cleanup-haiku", request="Shorter.")
        self.assertEqual(made["kind"], "graph")
        self.assertTrue(any(name.endswith(".md") for name in made["sent"]["files"]))
        (self.root / "Tidy").mkdir()
        chain.save(self.home, "Tidy", chain.load(self.home, "Tidy")["revision"], [dict(type="trim")])
        self.asked.clear()
        self.refused("cannot take over", new_name="Other", based_on="Tidy", request="Shorter.")
        self.refused("no Python or text files", name="Tidy", request="Shorter.")
        self.assertEqual(self.asked, [])

    def test_requests_that_make_no_sense_ask_no_model(self):
        for message, data in (("request", dict(name="Book")), ("request", dict(name="Book", request="  ")),
                              ("request", dict(name="Book", request=7)), ("No post-processor is active", dict(request="A")),
                              ("based_on belongs", dict(request="A", based_on="Book")),
                              ("say in based_on", dict(request="A", name="Book", new_name="B")),
                              ("already exists", dict(request="A", new_name="Book")),
                              ("special meaning", dict(request="A", new_name="current")),
                              ("without slashes", dict(request="A", new_name="Work/Notes")),
                              ("Unknown post-processor", dict(request="A", name="../outside")),
                              ("Unknown writer.*luna.*haiku", dict(request="A", name="Book", writer="opus"))):
            with self.subTest(data):
                self.refused(message, **data)
        for key in (None, "", "../secret", "00000000", 7):
            with self.subTest(key):
                self.refused("draft", "save", draft=key)
        self.assertEqual(self.asked, [])

    def test_a_long_diff_is_cut_and_old_drafts_go(self):
        self.reply = {"Book/edit.py": studio.STARTER + "# a line of text\n" * 2000}
        with patch.object(authoring, "KEPT", 2):
            made = [self.call("draft", name="Book", request="More.") for _ in range(3)][-1]
        self.assertEqual(len(made["diff"]), authoring.SHOWN)
        self.assertIn(made["draft"], made["diff_shortened"])
        self.assertEqual(len(list(self.drafts.iterdir())), 2)
        self.call("save", draft=made["draft"])

    def test_a_model_that_never_answers(self):
        async def wait(*_):
            await asyncio.sleep(30)
        with patch.object(author, "generate", wait), patch.object(authoring, "SECONDS", .01):
            with self.assertRaisesRegex(RuntimeError, "Nothing was written"):
                self.call("draft", name="Book", request="Wait.")


if __name__ == "__main__":
    unittest.main()
