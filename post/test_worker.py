"""Exercise real Python workers. Provider tests intercept the transport before sending."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import Conversation, Tier, endpoints, judges
from .stand_in import StandIn
from .files import program
from .syntax import HEADER, FOOTER
from .worker import execute, launch, output


class ExecutionTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.child = self.root / "format.py"
        self.child.write_text("from gruve.post import prompt\ndef process(v) -> Transcript: return v.with_text(prompt('format.md') + v.text)")
        self.entry = self.root / "main.graph.py"
        self.entry.write_text(HEADER + "said = source()\nresult = node('format.py', said)\nprocess = graph(result)\n" + FOOTER)
        self.prompt = self.root / "format.md"
        self.prompt.write_text("notes · ")

    async def test_files_belong_to_the_entry_directory_even_with_shared_nodes(self):
        folder = self.root/"private"
        folder.mkdir()
        entry = folder/"main.graph.py"
        entry.write_text(HEADER + "said = source()\nstep = node('../format.py', said)\nprocess = graph()\n" + FOOTER)
        self.child.write_text("""from pathlib import Path
def process(v) -> Transcript:
    log = Path('visits.txt')
    count = int(log.read_text()) + 1 if log.exists() else 1
    log.write_text(str(count))
    return v.with_text(str(count))
""")
        plan = program(self.root, entry)
        self.assertEqual((plan.name, program(self.root, self.entry).name), ("private", self.root.name))
        self.assertEqual(output(await execute(plan, "one")), "1")
        self.assertEqual(output(await launch(self.root, entry, "two")), "2")
        self.assertFalse((self.root/"visits.txt").exists())
        self.assertEqual((folder/"visits.txt").read_text(), "2")

    def test_the_command_runs_a_graph_that_uses_a_file_beside_its_folder(self):
        from contextlib import redirect_stdout
        from io import StringIO
        from ..service.__main__ import main
        entry = self.root/"private"/"main.graph.py"
        entry.parent.mkdir()
        entry.write_text(HEADER + "said = source()\nstep = node('../format.py', said)\nprocess = graph(step)\n" + FOOTER)
        for file in (entry, self.entry, self.child):
            with self.subTest(file=file), patch("sys.argv", ["gruve", "post", str(file)]), \
                    patch("sys.stdin", StringIO("six")), redirect_stdout(StringIO()) as shown:
                self.assertEqual(main(), 0)
            self.assertEqual(shown.getvalue(), "notes · six")

    def by_hand(self, file, text="six"):
        """What `echo six | python file` prints, and its exit status."""
        import subprocess
        import sys
        home = Path(__file__).parents[1] / "core/python"
        return subprocess.run([sys.executable, str(file)], input=text, capture_output=True, text=True,
                              env={"PYTHONPATH": str(home), "PATH": "/usr/bin", "HOME": str(self.root), "XDG_CONFIG_HOME": str(self.root)})

    def test_a_graph_that_fails_when_run_by_hand_says_so_in_one_line(self):
        self.child.write_text("from gruve.post import Conversation, endpoints\n\n\nasync def process(said: str) -> str:\n"
                              "    return (await endpoints.OPENAI_RESPONSES.send(Conversation().append_user(said), model='m')).text\n")
        done = self.by_hand(self.entry)
        self.assertEqual((done.returncode, done.stdout), (1, ""))
        self.assertEqual(done.stderr, "NoSignIn: No openai key is saved. Add one with: gruve keys set openai\n")

    def test_a_mistake_in_a_node_is_one_line_with_its_place(self):
        self.child.write_text("def process(said: str) -> str:\n    if said:\n        raise ValueError('two\\n  lines')\n    return said\n")
        done = self.by_hand(self.entry)
        self.assertEqual((done.returncode, done.stderr), (1, "format.py, line 3: ValueError: two lines\n"))
        self.child.write_text(self.child.read_text() + "\n\nfrom gruve.post import run\nrun(process)\n")
        done = self.by_hand(self.child)
        self.assertEqual((done.returncode, done.stderr), (1, "format.py, line 3: ValueError: two lines\n"))

    async def test_shared_prompt_changes_invalidate_a_review(self):
        plan = program(self.root, self.entry)
        result = await execute(plan, "two")
        self.assertEqual(output(result), "notes · two")
        self.assertIsNone(result["delivery"])
        self.assertFalse(result["events"])
        self.prompt.write_text("different")
        with self.assertRaises(ValueError):
            await execute(plan, "two")

    async def test_unwritten_source_takes_effect_only_in_the_scratch_run(self):
        initial = self.child.read_text()
        reply = await launch(self.root, self.child, "one", draft="def process(v) -> Transcript: print(3); return v.map(str.upper)")
        self.assertEqual(output(reply), "ONE")
        self.assertEqual(self.child.read_text(), initial)
        self.assertTrue(reply["events"])

    async def test_trial_sees_the_edited_function_and_prompt_without_publishing_either(self):
        saved = program(self.root, self.entry)
        for code in (self.child.read_text(), "from gruve.post import prompt as read\n"
                     "def process(v) -> Transcript: return v.with_text(read('format.md') + v.text)"):
            linked = {self.child: code.replace("+ v.text", "+ v.text.upper()"), self.prompt: "draft · "}
            reply = await launch(self.root, self.entry, "two", draft=self.entry.read_text(), linked=linked)
            self.assertEqual(output(reply), "draft · TWO")
            self.assertEqual(output(await execute(saved, "two")), "notes · two")
            with self.assertRaises(ValueError):
                await launch(self.root, self.entry, "two", revision=saved.revision, linked=linked)
        with self.assertRaises(ValueError):
            await launch(self.root, self.entry, "two", linked={self.root.parent/"outside.py": ""})

    async def test_replay_reports_an_observer_failure_without_exposing_its_message(self):
        self.child.write_text("""from gruve.post import defer
async def crash(v):
    raise ValueError(v.text)
async def process(v) -> Transcript:
    defer(crash(v))
    return v
""")
        plan = program(self.root, self.entry)
        with self.assertRaisesRegex(ValueError, "format.py.*ValueError"):
            await execute(plan, "secret")
        pending = []
        result = await execute(plan, "white", supervise=pending.append)
        self.assertEqual(output(result), "white")
        self.assertEqual(len(pending), 1)
        with self.assertRaisesRegex(RuntimeError, "exited"):
            await pending[0]

    async def test_supervisor_can_cancel_deferred_work_and_reap_worker(self):
        self.child.write_text("""from gruve.post import defer
from pathlib import Path
import os, asyncio
async def process(v) -> Transcript:
    Path("worker.pid").write_text(str(os.getpid()))
    defer(asyncio.Event().wait())
    return v
""")
        pending = []
        async with asyncio.timeout(4):
            result = await execute(program(self.root, self.entry), "test", supervise=pending.append)
            self.assertTrue(result["deferred"])
            self.assertEqual(len(pending), 1)
            pid = (self.root/"worker.pid").read_text()
            pending[0].cancel()
            with self.assertRaises(asyncio.CancelledError):
                await pending[0]
            self.assertFalse((Path("/proc") / pid).exists())

    async def test_worker_error_reports_location_without_secrets_or_transcript(self):
        self.child.write_text("def process(v) -> Transcript: raise RuntimeError('secret' + v.text)")
        with self.assertRaises(ValueError) as exc:
            await execute(program(self.root, self.entry), "never show this")
        self.assertIn("format.py", str(exc.exception))
        self.assertNotIn("secret", str(exc.exception))
        self.assertNotIn("never show", str(exc.exception))

    async def test_no_output_and_empty_text_are_distinct(self):
        for code, expected in [("None", None), ("v.with_text('')", ""), ("v.with_text(None)", None)]:
            with self.subTest(code=code):
                self.child.write_text("def process(v) -> Transcript: return " + code)
                reply = await execute(program(self.root, self.entry), "input")
                self.assertEqual(output(reply), expected)
                self.assertEqual(len(reply["values"]), 0 if code == "None" else 1)

    async def test_refuse_links_and_recursion(self):
        self.prompt.unlink()
        self.prompt.symlink_to(self.entry)
        with self.assertRaisesRegex(ValueError, "without links"):
            program(self.root, self.entry)
        self.child.write_text(self.entry.read_text())
        with self.assertRaisesRegex(ValueError, "only as its folder’s main.graph.py"):
            program(self.root, self.entry)
        loop = self.root/"loop"/"main.graph.py"
        loop.parent.mkdir()
        loop.write_text(self.entry.read_text().replace("format.py", "../main.graph.py"))
        self.entry.write_text(self.entry.read_text().replace("format.py", "loop/main.graph.py"))
        with self.assertRaisesRegex(ValueError, "Recursive"):
            program(self.root, self.entry)


class Explaining(unittest.TestCase):
    def test_the_library_says_what_to_change_and_any_other_message_stays_private(self):
        from .endpoints import Refused, Unsupported
        from .transcript import NodeError
        from .worker import explain
        root = Path(__file__).parent

        def raised(error):
            try:
                raise error
            except Exception as caught:
                return explain(caught, root)
        self.assertRegex(raised(Refused("Anthropic API", 400, "Use adaptive thinking.")),
                         r"^test_worker\.py · line \d+ · Anthropic API refused the request \(HTTP 400\)\. "
                         r"It said: Use adaptive thinking\.$")
        self.assertRegex(raised(Unsupported("Codex subscription does not take tier=FLEX. It takes PRIORITY or ULTRAFAST.")),
                         r"^test_worker\.py · line \d+ · Codex subscription does not take tier=FLEX\.")
        self.assertEqual(raised(NodeError("edit.py: process needs a return type.")), "edit.py: process needs a return type.")
        self.assertRegex(raised(ValueError("the transcript")), r"^test_worker\.py · line \d+ · ValueError$")


class Requests(unittest.IsolatedAsyncioTestCase):
    async def test_decision_starter_keeps_text_and_attaches_a_probability(self):
        from . import studio, Transcript
        from .runtime import Runtime
        from ..service.pipeline import Home
        home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        home.ensure()
        entry = studio.make_processor(home, "Tag questions", source=studio.NEW_SCORE)
        with StandIn(score=.37) as provider:
            result = await Runtime(home.presets).evaluate(entry.path, Transcript("Tomorrow morning"))
        self.assertEqual(result.delivery, "Tomorrow morning")
        self.assertEqual(result.values[0].data["question"], .37)
        request, = provider.requests
        self.assertEqual((request.url, request.model), ("https://api.openai.com/v1/decisions", "gpt-6-luna"))

    async def test_model_starters_send_one_system_prompt_and_one_user_turn(self):
        from . import studio, Transcript
        from .runtime import Runtime
        from ..service.pipeline import Home
        home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        home.ensure()
        for name, source in (("One", studio.NEW_MODEL), ("Two", studio.MODEL_WITH_PROMPT)):
            entry = studio.make_processor(home, name, source=source)
            if source is studio.MODEL_WITH_PROMPT:
                (entry.path.parent / "system-prompt.md").write_text(studio.MODEL_PROMPT)
            with StandIn("Fixed.") as provider:
                result = await Runtime(home.presets).evaluate(entry.path, Transcript("teh words"))
            self.assertEqual(result.delivery, "Fixed.")
            request, = provider.requests
            self.assertEqual(request.url, "https://api.openai.com/v1/responses")
            self.assertTrue(request.system.startswith("Fix spelling."))
            self.assertEqual(request.turns, [("user", "teh words")])
            self.assertEqual((request.body["service_tier"], request.body["reasoning"]), ("priority", {"effort": "low"}))

    async def test_a_refusal_reaches_the_node_as_refused_with_the_providers_sentence(self):
        chat = Conversation(system="Make a title.")
        chat.append_user("original")
        with StandIn(lambda request: (400, "Use adaptive thinking.")):
            with self.assertRaisesRegex(endpoints.Refused, r"HTTP 400\)\. It said: Use adaptive thinking\."):
                await endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5")
        with StandIn(score=.2):
            self.assertEqual(await judges.ask(endpoints.OPENROUTER_DECISIONS, "New topic?", "x", model="typesafe/jev-1.16"), .2)
        self.assertIs(Tier("priority"), Tier.PRIORITY)
class Allowed(unittest.TestCase):
    def test_a_run_may_take_as_long_as_the_timeouts_written_in_it_ask(self):
        from .worker import allowed
        self.assertEqual(allowed(['endpoint(model="m")', "endpoint(timeout=None)"]), 90)
        self.assertEqual(allowed(['endpoint(model="m", timeout=300)']), 390)
        self.assertEqual(allowed(["endpoint(timeout=120.5)\n", "endpoint(timeout=30)"]), 240.5)
        self.assertEqual(allowed(["endpoint(timeout=wait)"]), 690)  # Wired in, so not known yet.


