"""Exercise real Python workers. Provider tests intercept the transport before sending."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from . import HAIKU, JEV, LUNA, ask, score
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
        for code in (self.child.read_text(), "from gruve.shape.filters.cleanup import instructions\n"
                     "def process(v) -> Transcript: return v.with_text(instructions(__file__, 'format.md') + v.text)"):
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
    def test_a_refusal_is_explained_and_any_other_message_stays_private(self):
        from .models import Refused
        from .worker import explain
        root = Path(__file__).parent

        def raised(error):
            try:
                raise error
            except ValueError as caught:
                return explain(caught, root)
        self.assertRegex(raised(Refused(400, "Use adaptive thinking.")),
                         r"^test_worker\.py · line \d+ · the provider refused \(HTTP 400\): Use adaptive thinking\.$")
        self.assertRegex(raised(ValueError("the transcript")), r"^test_worker\.py · line \d+ · ValueError$")


class Models(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.enterContext(patch("gruve.core.signin.keys.load_key", return_value="stub"))
        self.enterContext(patch("gruve.shape.filters.cleanup.load_key", return_value="stub"))
        self.client = self.enterContext(patch("gruve.post.models._request"))

    async def test_score_keeps_the_distribution_and_sets_no_threshold(self):
        for model, reply, path in [
            (LUNA, [{"name": "topic", "type": "predicate", "probability": .33}], "/v1/decisions"),
            (JEV, {"topic": {"type": "noul", "noul": .33}}, "/api/v1/decisions"),
        ]:
            self.client.return_value = json.dumps({"answers": reply}).encode()
            self.assertEqual(await score(model, "value", topic="New topic?"), {"topic": .33})
            self.assertEqual(self.client.call_args.args[1], path)
        self.client.return_value = b'{"answers":{"topic":{"type":"noul","noul":true}}}'
        with self.assertRaises(ValueError):
            await score(JEV, "x", topic="question")

    async def test_decision_starter_keeps_text_and_attaches_a_probability(self):
        from . import studio, Transcript
        from .runtime import Runtime
        from ..service.pipeline import Home
        home = Home(Path(self.enterContext(tempfile.TemporaryDirectory())))
        home.ensure()
        entry = studio.make_processor(home, "Tag questions", source=studio.NEW_SCORE)
        self.client.return_value = b'{"answers":[{"name":"question","type":"predicate","probability":0.37}]}'
        result = await Runtime(home.presets).evaluate(entry.path, Transcript("Tomorrow morning"))
        self.assertEqual(result.delivery, "Tomorrow morning")
        self.assertEqual(result.values[0].data["question"], .37)
        self.assertEqual(self.client.call_args.args[1], "/v1/decisions")
        self.assertEqual(self.client.call_args.args[3]["model"], LUNA.name)

    async def test_instructions_are_arbitrary_and_haiku_is_called_directly(self):
        self.client.return_value = b'{"stop_reason":"end_turn","content":[{"type":"text","text":"new"}]}'
        self.assertEqual(await ask(HAIKU, "original", instructions="Make a title."), "new")
        host, path, _, data = self.client.call_args.args
        self.assertEqual((host, path), ("api.anthropic.com", "/v1/messages"))
        self.assertEqual(data["system"], "Make a title.")
        self.assertEqual(data["messages"][0]["content"], "original")

    async def test_openai_only_accepts_a_completed_stream(self):
        self.client.return_value = b'data: {"type":"response.output_text.delta","delta":"x"}\n\n'
        with self.assertRaises(RuntimeError):
            await ask(LUNA, "test", instructions="annotate")
        self.assertEqual(self.client.call_args.args[3]["service_tier"], "priority")
