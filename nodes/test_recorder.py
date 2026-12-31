"""A graph made with the nodes, as the recorder runs it: pinned, in its own process, then pasted."""
import asyncio
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from . import compiler, mine, store
from .graph import INTO, Link
from .prelude import Method, Provider
from ..deliver.input_methods import BUILTIN_INPUTS
from ..post import library, studio
from ..post.files import program
from ..post.syntax import FOOTER, HEADER
from ..post.worker import Failed, execute, launch, output
from ..service import reprocess
from ..service.pipeline import Execution, Home, deliver
from ..shape.filters import gallery
from ..shape.filters import library as presets

SAID = Link(INTO, "transcript")


@unittest.skipIf(compiler.interpreter() is None, "Coconut is not installed, so no graph can be compiled")
class Recorder(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.home = Home(self.root / "config")
        self.home.ensure()
        self.nodes = self.home.root / "nodes"
        self.nodes.mkdir()
        mine.use(self.nodes)
        self.sent = self.root / "sent"
        for name in ("chosen", "ctrl-v", "type"):
            self.method(name)
        self.home.select_input("chosen")

    def method(self, name):
        path = self.home.inputs / name
        path.write_text(f"#!{sys.executable}\nimport json, sys\n"
                        f"print(json.dumps([{name!r}, sys.stdin.read()]), file=open({str(self.sent)!r}, 'a'))\n")
        path.chmod(0o755)

    def pasted(self):
        return [tuple(json.loads(line)) for line in self.sent.read_text().splitlines()] if self.sent.exists() else []

    def own(self, name, body):
        (self.nodes / f"{name}.py").write_text(f"def {name}(text: str) -> str:\n    {body}\n")

    def graph(self, *pastes, name="notes"):
        """One Paste for each (method, *nodes before it), all from the words."""
        doc = store.create(self.home.presets, name)
        for method, *steps in pastes:
            link = SAID
            for step in steps:
                doc.graph, box = doc.graph.add(doc.specs[step])
                doc.graph = doc.graph.connect(link, box, "text", doc.specs)
                link = Link(box, doc.graph.outputs(box, doc.specs)[0].key)
            doc.graph, box = doc.graph.add(doc.specs["paste"], values={"method": method} if method else None)
            doc.graph = doc.graph.connect(link, box, "content", doc.specs)
        store.save(doc)
        return doc

    def chain(self, name, *steps):
        """These nodes one after the other, each reading the one before it."""
        doc, link = store.create(self.home.presets, name), SAID
        for step in steps:
            kind, values = step if isinstance(step, tuple) else (step, None)
            doc.graph, box = doc.graph.add(doc.specs[kind], values=values)
            for socket in doc.graph.sockets(box, doc.specs)[:1]:
                doc.graph = doc.graph.connect(link, box, socket.key, doc.specs)
            link = Link(box, next((out.key for out in doc.graph.outputs(box, doc.specs)), ""))
        store.save(doc)
        return doc

    def pin(self, doc):
        return program(self.home.presets, doc.path.with_suffix(".py"))

    async def deliver(self, text, **more):
        async def ignore(**_):
            pass
        return await deliver(self.home.resolve(), text, ignore, **more)

    async def test_each_paste_uses_its_own_method_in_order(self):
        self.own("later", "import time; time.sleep(.2); return text.upper()")
        self.graph((None, "strip"), (Method.TYPE, "later"))
        self.home.select_preset("notes")
        seen, execution = [], Execution(self.home.resolve())

        async def before(text):
            seen.append((text, len(self.pasted())))
        self.assertIsNone(await self.deliver(" hey ", before_delivery=before, execution=execution))
        self.assertEqual(self.pasted(), [("chosen", "hey"), ("type", " HEY ")])
        self.assertEqual(seen, [("hey\n HEY ", 0), ("hey\n HEY ", 1)])  # The window is checked before each one.
        self.assertIsNone(execution.retained)

    async def test_the_caller_knows_how_many_pastes_follow(self):
        self.graph((None,), (Method.CTRL_V,), (None,))
        self.home.select_preset("notes")
        execution, sent = Execution(self.home.resolve()), []

        async def send(method, text):
            sent.append((method.name, execution.remaining))
        await self.deliver("x", send=send, execution=execution)
        self.assertEqual(sorted(name for name, _ in sent), ["chosen", "chosen", "ctrl-v"])
        self.assertEqual([left for _, left in sent], [2, 1, 0])

    async def test_a_missing_method_stops_before_the_first_paste(self):
        self.own("elsewhere", "from gruve.nodes.run import Paste, here; here().pastes.append(Paste(text, 'gone')); return text")
        self.graph((None, "elsewhere"))
        self.home.select_preset("notes")
        kept = []

        async def before(text):
            kept.append(text)
        with self.assertRaisesRegex(RuntimeError, "no input method named gone.*Nothing was pasted"):
            await self.deliver("hey", before_delivery=before)
        self.assertEqual((self.pasted(), kept), ([], ["hey\nhey"]))

    async def test_a_changed_method_stops_before_the_first_paste(self):
        self.graph((Method.TYPE,), (None,))
        self.home.select_preset("notes")
        execution = Execution(self.home.resolve())
        method = self.home.inputs / "chosen"
        method.write_text(method.read_text() + "# changed\n")
        with self.assertRaisesRegex(RuntimeError, "changed after selection"):
            await self.deliver("hey", execution=execution)
        self.assertEqual(self.pasted(), [])

    async def test_a_deleted_builtin_method_is_restored(self):
        self.graph((Method.CTRL_V,))
        self.home.select_preset("notes")
        (self.home.inputs / "ctrl-v").unlink()
        sent = []

        async def send(method, text):
            sent.append((method.name, method.read_text(), text))
        await self.deliver("hey", send=send)
        self.assertEqual(sent, [("ctrl-v", BUILTIN_INPUTS["ctrl-v"], "hey")])

    async def test_a_failing_node_pastes_nothing_and_keeps_the_words(self):
        self.own("broken", "import time; time.sleep(.1); raise ValueError('no such page')")
        doc = self.graph((None,), (None, "broken"))
        self.home.select_preset("notes")
        execution = Execution(self.home.resolve())
        await self.deliver("my words", execution=execution)
        self.assertEqual(execution.retained, ("Processing failed", "my words"))
        self.assertEqual(self.pasted(), [])
        with self.assertRaisesRegex(Failed, "Broken: ValueError: no such page") as problem:
            await launch(self.home.presets, doc.path.with_suffix(".py"), "my words")
        states = {(event["name"], event["state"]) for event in problem.exception.events}
        self.assertTrue({("pasted", "done"), ("broken_1", "error")} <= states, states)
        failed = await self.refused(self.pin(doc))
        self.assertEqual((str(failed), failed.events), ("Broken: ValueError", []))  # A recording keeps no trace, and no words.

    async def test_a_node_that_is_given_up_does_not_hold_back_the_rest(self):
        self.own("slow", "import time; time.sleep(20); return text")
        doc = self.chain("hurry", "slow", ("time_limit", {"seconds": .05}), "fallback", "paste")
        doc.graph = doc.graph.connect(SAID, doc.graph.boxes[2].name, "answer_2", doc.specs)
        store.save(doc)
        async with asyncio.timeout(10):
            self.assertEqual((await execute(self.pin(doc), "my words"))["delivery"], "my words")

    async def test_two_dictations_at_once_both_stay_in_the_conversation(self):
        doc = self.chain("talk", "load_json", "append_user", ("wait", {"seconds": .3}), "save_json")
        doc.graph = doc.graph.connect(SAID, doc.graph.boxes[1].name, "text", doc.specs)
        store.save(doc)
        plan = self.pin(doc)
        await asyncio.gather(*(execute(plan, text) for text in ("one", "two", "three")))
        turns = json.loads((doc.path.parent / "conversation.json").read_text())
        self.assertEqual(sorted(turn["content"] for turn in turns), ["one", "three", "two"])

    async def test_stopping_a_graph_stops_the_program_it_runs(self):
        began, late = self.root / "began", self.root / "late"
        script = f"sh -c 'touch {began}; (sleep 1; touch {late}) & wait'"
        doc = self.chain("program", ("run_program", {"command": script}), "paste")
        run = asyncio.create_task(execute(self.pin(doc), "x"))
        async with asyncio.timeout(20):
            while not began.exists():
                await asyncio.sleep(.02)
        run.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await run
        await asyncio.sleep(1.3)
        self.assertFalse(late.exists())

    async def refused(self, plan):
        with self.assertRaises(Failed) as problem:
            await execute(plan, "x")
        return problem.exception

    async def test_an_unsaved_graph_runs_as_studio_tests_it(self):
        doc = self.graph((None,))
        self.own("double", "return text * 2")
        doc.specs = store.catalogue()
        doc.graph = doc.graph.connect(None, "pasted", "content", doc.specs)
        doc.graph, box = doc.graph.add(doc.specs["double"])
        doc.graph = doc.graph.connect(SAID, box, "text", doc.specs).connect(Link(box, "result"), "pasted", "content", doc.specs)
        reply = await launch(self.home.presets, doc.path.with_suffix(".py"), "ab" * 3000, draft=store.python(doc))
        self.assertEqual(reply["pastes"], [dict(text="ab" * 6000, method="")])
        self.assertEqual((reply["delivery"], reply["values"]), ("ab" * 6000, []))
        value, = [event["value"] for event in reply["events"] if event["state"] == "value"]
        self.assertEqual(value, ("ab" * 2000) + "…")
        self.assertEqual(output(await execute(self.pin(doc), "x")), "x")

        new = self.home.presets / "unsaved" / "main.graph.py"
        self.assertEqual((await launch(self.home.presets, new, "ab", draft=store.python(doc)))["delivery"], "abab")
        self.assertFalse(new.parent.exists())

    async def test_an_edited_graph_is_refused_until_it_is_saved(self):
        doc = self.graph((None,))
        python = doc.path.with_suffix(".py")
        doc.path.write_text(doc.path.read_text() + "\n")
        with self.assertRaisesRegex(ValueError, r"main\.graph\.coco was edited after it was compiled\. Open it in Studio"):
            self.pin(doc)
        store.save(doc)
        self.assertTrue(self.pin(doc).graph)
        text = python.read_text()
        python.write_text(text.replace("sha256:", "sha1:"))
        with self.assertRaisesRegex(ValueError, "was edited after"):
            self.pin(doc)
        python.unlink()
        with self.assertRaisesRegex(ValueError, "not compiled yet"):
            self.home.select_preset("notes")
        self.assertIn("notes", self.home.processor_names())
        python.write_text(text)
        python.chmod(0o700)
        doc.path.unlink()
        with self.assertRaisesRegex(ValueError, "main.graph.coco is missing"):
            self.pin(doc)

    async def test_the_revision_covers_the_nodes_inside_the_nodes(self):
        self.own("inner", "return text + '!'")
        outer = store.create_node("outer")
        outer.graph, box = outer.graph.add(outer.specs["inner"])
        outer.graph = outer.graph.connect(Link(INTO, "text"), box, "text", outer.specs)
        from .graph import Result
        outer.graph = outer.graph.set_results([Result("result", Link(box, "result"))])
        store.save(outer)
        doc = self.graph((None, "outer"))
        before = self.pin(doc)
        self.assertEqual((await execute(before, "hey"))["delivery"], "hey!")
        self.own("inner", "return text + '?'")
        self.assertNotEqual(self.pin(doc).revision, before.revision)
        with self.assertRaises(ValueError):
            await execute(before, "hey")
        self.assertEqual((await execute(self.pin(doc), "hey"))["delivery"], "hey?")

        place = self.nodes / "inner.py"
        text = place.read_text()
        place.unlink()
        with self.assertRaisesRegex(ValueError, "no node named inner"):
            self.pin(doc)
        (self.root / "other.py").write_text(text)
        place.symlink_to(self.root / "other.py")
        with self.assertRaisesRegex(ValueError, "without links"):
            self.pin(doc)
        place.unlink()
        self.own("inner", "return text")
        drawing = self.nodes / "outer.coco"
        drawing.write_text(drawing.read_text() + "\n")
        with self.assertRaisesRegex(ValueError, "outer.coco was edited after it was compiled"):
            self.pin(doc)

    async def test_a_node_that_changes_while_a_recording_starts_or_runs(self):
        beta, now = self.nodes / "beta.py", self.root / "now"
        change = f"from pathlib import Path\nif Path({str(now)!r}).exists(): Path({str(beta)!r}).write_text('def beta(text: str) -> str: return \"new\"')\n"
        self.own("beta", "return text + ' old'")
        alpha = "def alpha(text: str) -> str:\n"
        (self.nodes / "alpha.py").write_text(alpha + "    " + change.replace("\n", "\n    ") + "return text\n")
        doc = self.chain("late", "alpha", "split", ("for_each", {"node": "beta"}), "join_items", "paste")
        plan = self.pin(doc)
        now.touch()  # The first node changes the second one while the graph runs. The recording stays what it was.
        self.assertEqual((await execute(plan, "said"))["delivery"], "said old")
        self.assertIn("new", beta.read_text())
        now.unlink()
        self.own("beta", "return text + ' old'")
        (self.nodes / "alpha.py").write_text(change + alpha + "    return text\n")
        plan = self.pin(doc)
        now.touch()  # And here while it is read, after the check that nothing has changed.
        self.assertEqual(str(await self.refused(plan)), "A node was changed while this was starting. Nothing was run.")

    def test_the_companies_are_known_without_running_the_graph(self):
        doc = self.graph((None,))
        self.assertEqual(self.pin(doc).providers, ())
        doc.graph, one = doc.graph.add(doc.specs["endpoint"])
        store.save(doc)
        self.assertEqual(self.pin(doc).providers, ("Anthropic",))
        doc.graph, _ = doc.graph.add(doc.specs["endpoint"], values={"provider": Provider.CODEX, "model": "gpt-6-luna"})
        store.save(doc)
        self.assertEqual(self.pin(doc).providers, ("Anthropic", "OpenAI"))

        doc = self.graph((None,), name="asks")
        doc.graph, box = doc.graph.add(doc.specs["judge"], values={"question": "Is it late?"})
        doc.graph = doc.graph.connect(SAID, box, "text", doc.specs)
        store.save(doc)
        self.assertEqual(self.pin(doc).providers, ("OpenAI",))

    def test_the_command_runs_a_graph_with_the_nodes_beside_the_library(self):
        self.own("shout", "return text.upper()")
        doc = self.graph((None, "shout"))
        made = subprocess.run([sys.executable, "-m", "gruve.service", "--config", self.home.root / "config.toml", "post",
                               doc.path.with_suffix(".py")], input="hey", capture_output=True, text=True)
        self.assertEqual((made.stdout, made.stderr), ("HEY", ""))

    async def test_copies_and_renames_take_the_drawing_and_its_layout_along(self):
        self.own("shout", "return text.upper()")
        doc = self.graph((None, "shout"))
        doc.places = {"pasted": (10, 20)}
        store.save(doc)
        files = {"main.graph.coco", "main.graph.py", ".main.graph.layout.json"}
        studio.duplicate_processor(self.home, "notes", "copy")
        row = gallery.document(self.home, "notes")
        gallery.duplicate(self.home, "notes", row["stamp"], "second")
        presets.rename_filter(self.home, self.home.presets / "second", "third")
        for name in ("copy", "third"):
            folder = self.home.presets / name
            self.assertEqual({path.name for path in folder.iterdir()}, files)
            self.assertEqual(store.open_graph(folder / store.ENTRY).places, {"pasted": (10, 20)})
            self.assertEqual((await execute(program(self.home.presets, folder / "main.graph.py"), "x"))["delivery"], "X")
        self.assertIn("copy", self.home.processor_names())
        entry = next(item for item in library.entries(self.home.presets) if item.path == doc.path)
        with self.assertRaisesRegex(ValueError, "Move their folder instead"):
            library.move(self.home, doc.path, self.home.presets / "copy" / "other.coco", entry.stamp)

    async def test_history_runs_it_without_pasting(self):
        self.graph((None,), (Method.TYPE,))
        plan = reprocess.inspect(self.home, "notes")
        self.assertEqual((await reprocess.process(self.home, plan, "hey"))[0], "hey\nhey")
        self.assertEqual(self.pasted(), [])

    async def test_an_earlier_graph_behaves_as_before(self):
        folder = self.home.presets / "earlier"
        folder.mkdir()
        entry = folder / "main.graph.py"
        entry.write_text(HEADER + "said = source()\nsent = paste(said)\nprocess = graph()\n" + FOOTER)
        entry.chmod(0o700)
        self.home.select_preset("earlier")
        await self.deliver("hey")
        self.assertEqual(self.pasted(), [("chosen", "hey")])
        reply = await execute(program(self.home.presets, entry), "hey")
        self.assertEqual((reply["pastes"], reply["delivery"]), ([dict(text="hey", method="")], "hey"))

        self.graph((None,))
        entry.write_text(HEADER + "said = source()\nout = node('../notes/main.graph.py', said)\nprocess = graph(out)\n" + FOOTER)
        with self.assertRaisesRegex(ValueError, "earlier graph cannot call it"):
            program(self.home.presets, entry)


if __name__ == "__main__":
    unittest.main()
