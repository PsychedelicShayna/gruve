"""Contracts the editor, terminal and recorder must agree on."""
import asyncio
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from . import Transcript, source
from .diagram import Wire
from .runtime import Runtime
from .syntax import HEADER, FOOTER, create, read


class Values(unittest.TestCase):
    def test_absence_is_not_none_in_a_value(self):
        self.assertEqual(Transcript("one").map(lambda _: None), Transcript(None))
        self.assertEqual(Transcript("").map(lambda _: "present").text, "present")
        self.assertEqual(Transcript().map(str.upper).text, None)

    def test_even_nested_data_cannot_leak_mutation_between_copies(self):
        start = [dict(items=[1, "two"])]
        item = Transcript(data={"rows": start})
        start.clear()
        self.assertEqual(item.data["rows"][0]["items"], (1, "two"))
        with self.assertRaises(TypeError):
            item.data["rows"][0]["items"] = "oops"
        self.assertNotIn("new", item.data)
        self.assertEqual(item.with_data(new=3).data["new"], 3)

    def test_real_python_round_trip_retain_notes_and_spacing(self):
        text = HEADER + "said = source()\n# shared\ncleaned  = node( 'é.py', said )  # keep\nprocess = graph(cleaned)\n" + FOOTER
        doc = read(text)
        self.assertEqual(doc.write(doc.diagram), text)
        changed, key = doc.diagram.add(origin="cleaned", kind="paste")
        self.assertEqual(key, "deliver")
        self.assertIn("# shared\ncleaned  = node( 'é.py', said )  # keep", doc.write(changed))
        self.assertEqual(read(doc.write(changed)).diagram, changed)
        self.assertTrue(callable(source))

    def test_graph_editing_reorders_bindings_and_rejects_duplicate_wires_and_cycles(self):
        diagram = read(create()).diagram
        diagram, left = diagram.add("left.py", "said")
        diagram, right = diagram.add("right.py", "said")
        diagram = diagram.with_wires(left, (Wire(right),))
        self.assertLess(create(diagram).index("right ="), create(diagram).index("left ="))
        with self.assertRaisesRegex(ValueError, "already"):
            diagram.with_wires(left, (Wire(right), Wire(right)))
        with self.assertRaisesRegex(ValueError, "itself"):
            diagram.with_wires(right, (Wire(left),))
        self.assertEqual(read(create(diagram.rename(right, "other"))).diagram.names[left].wires, (Wire("other"),))

    def test_only_a_small_subset_is_editable_and_inspection_does_not_execute_calls(self):
        for line in ("print('do not run')", "n = node(open('x'), said)", "n = node('x.py', said[1])",
                     "n = node('x.py', said, when='later')", "n = other(said)", "n = node('a', said); x=1"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                read(HEADER + f"said = source()\n{line}\nprocess = graph(said)\n" + FOOTER)


class Calls(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.engine = Runtime(self.root, trace=True)
        self.write("identity.py", "def process(v) -> Transcript: return v")
        self.write("wait.py", "import asyncio\nasync def process(v) -> Transcript:\n    await asyncio.sleep(.04)\n    return v.with_text('late')")

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(exist_ok=True)
        path.write_text(text + "\n")
        return path

    def graph(self, body, name="main.graph.py"):
        return self.write(name, HEADER + "said = source()\n" + body + "\n" + FOOTER)

    async def run_graph(self, body):
        path = self.graph(body)
        self.engine.modules.pop(path, None)  # A test may run several graphs under the same name.
        self.assertEqual(read(path.read_text()).diagram, self.engine.load(path).diagram)
        async with asyncio.timeout(3):
            return await self.engine.evaluate(path, Transcript("speech"))

    async def test_graph_without_exports_runs_effects_and_continues_from_paste(self):
        self.write("observe.py", "def process(v) -> Transcript: return None")
        self.write("suffix.py", "def process(v) -> Transcript: return v.with_text(v.text+'!')")
        result = await self.run_graph("""send = paste(said)
later = node('suffix.py', send)
side = node('observe.py', said)
process = graph()""")
        self.assertEqual([v.text for v in result.values], ["speech!"])
        self.assertEqual(result.delivery, "speech")
        self.assertIn(("side", "finished"), [(e["name"], e["state"]) for e in result.events])
        self.assertEqual(result.values[0].inputs[0].origin, "send")

    async def test_explicit_returns_still_leave_unselected_effects_off(self):
        result = await self.run_graph("""unused = paste(said)
keep = node('identity.py', said)
process = graph(keep)""")
        self.assertIsNone(result.delivery)
        self.assertEqual([v.text for v in result.values], ["speech"])

    async def test_race_ignores_an_early_failure_and_empty_text_then_stops(self):
        self.write("bad.py", "async def process(v) -> Transcript: raise TimeoutError()")
        self.write("empty.py", "async def process(v) -> Transcript: return v.with_text('  ')")
        self.write("never.py", "import asyncio\nasync def process(v) -> Transcript: await asyncio.Event().wait()")
        result = await self.run_graph("""bad = node('bad.py', said)
empty = node('empty.py', said)
valid = node('wait.py', said)
never = node('never.py', said)
send = paste(bad, empty, valid, never, when='race')
process = graph()""")
        self.assertEqual(result.delivery, "late")
        states = {(e["name"], e["state"]) for e in result.events}
        self.assertTrue({("bad", "error"), ("never", "withdrawn")} <= states)

    async def test_race_never_swallows_shared_and_nested_failures(self):
        self.write("bad.py", "async def process(v) -> Transcript: raise TimeoutError()")
        self.graph("send = paste(said)\nbad = node('../bad.py', send)\nprocess = graph()", "broken/main.graph.py")
        for kind in ("alone", "shared", "nested", "blank"):
            with self.subTest(kind=kind), self.assertRaises(ExceptionGroup):
                self.engine = Runtime(self.root)
                path = "broken/main.graph.py" if kind == "nested" else "bad.py"
                source = f"bad = node('{path}', said)\nslow = node('wait.py', said)\n"
                if kind == "blank":
                    self.write("bad.py", "def process(v) -> Transcript: return v.with_text('  ')")
                if kind == "shared":
                    source += "uses = node('identity.py', bad)\n"
                peers = ", slow" if kind in ("shared", "nested") else ""
                await self.run_graph(source + f"send = paste(bad{peers}, when='race')\nprocess = graph()")

    async def test_first_winner_cancels_only_unneeded_work(self):
        result = await self.run_graph("""slow = node('wait.py', said)
pick = node('identity.py', slow, said, when='first')
process = graph(pick)""")
        self.assertEqual([v.text for v in result.values], ["speech"])
        self.assertTrue(any(e["name"] == "slow" and e["state"] == "withdrawn" for e in result.events))
        self.assertIsNone(result.delivery)

    async def test_loser_also_needed_elsewhere_must_finish(self):
        result = await self.run_graph("""slow = node('wait.py', said)
pick = node('identity.py', slow, said, when='first')
keep = node('identity.py', slow)
process = graph(pick, keep)""")
        self.assertEqual([v.text for v in result.values], ["speech", "late"])

    async def test_all_settles_silent_wires_and_collects_in_wire_order(self):
        self.write("silence.py", "def process(v) -> Transcript: return None")
        self.write("join.py", "def process(v) -> Transcript: return v.with_text('/'.join(x.text for x in v.inputs))")
        result = await self.run_graph("""slow = node('wait.py', said)
quiet = node('silence.py', said)
joined = node('join.py', slow, quiet, said, when='all')
process = graph(joined)""")
        self.assertEqual(result.values[0].text, "late/speech")
        self.assertEqual([v.origin for v in result.values[0].history()], ["joined", "slow", "said"])

    async def test_simultaneous_and_queued_arrivals_behave_differently(self):
        self.write("split.py", "from collections.abc import Iterator\ndef process(v) -> Iterator[Transcript]:\n    yield v.with_text('late')\n    yield v.with_text('early')")
        self.write("pause.py", "import asyncio\nasync def process(v) -> Transcript:\n    if v.text=='late': await asyncio.sleep(.04)\n    return v")
        result = await self.run_graph("""split = node('split.py', said)
parallel = node('pause.py', split)
queued = node('pause.py', split, when='serial')
process = graph(parallel, queued)""")
        self.assertEqual([v.text for v in result.values], ["early", "late", "late", "early"])

    async def test_a_class_with_fields_has_one_output_per_field_and_a_none_field_sends_nothing(self):
        self.write("tag.py", """from collections.abc import Iterator
from dataclasses import dataclass
from gruve.post import Transcript
@dataclass
class Colours:
    green: Transcript | None = None
    blue: str | None = None
    red: Transcript | None = None
def process(v: Transcript) -> Iterator[Colours]:
    v = v.with_data(count=7)
    yield Colours(green=v, blue="one")
    yield Colours(blue="two")""")
        self.write("never.py", "def process(v) -> Transcript: raise RuntimeError('red was None')")
        self.write("words.py", "def process(word: str) -> str: return word + '!'")
        self.write("whole.py", "def process(all) -> str: return type(all).__name__ + ':' + str(all.blue)")
        result = await self.run_graph("""tagged = node('tag.py', said)
left = node('identity.py', tagged['green'])
right = node('words.py', tagged['blue'], when='serial')
hidden = node('never.py', tagged['red'])
every = node('whole.py', tagged, when='serial')
process = graph(left, right, hidden, every)""")
        self.assertEqual([(v.origin, v.text) for v in result.values], [
            ("left", "speech"), ("right", "one!"), ("right", "two!"), ("every", "Colours:one"), ("every", "Colours:two")])
        self.assertEqual(result.values[0].data["count"], 7)
        emitted = [(e["ports"], e["data"]) for e in result.events if e["name"] == "tagged" and e["state"] == "value"]
        self.assertEqual(emitted, [(("green", "blue"), {"green": {"text": "speech", "data": {"count": 7}}, "blue": "one", "red": None}),
                                   (("blue",), {"green": None, "blue": "two", "red": None})])

    async def test_a_wire_to_an_output_that_is_not_declared_says_which_exist(self):
        self.write("tag.py", """from dataclasses import dataclass
@dataclass
class Colours:
    green: str | None = None
def process(v: str) -> Colours:
    return Colours(green=v)""")
        self.write("end.py", "def process(v: str) -> None:\n    pass")
        for body, message in (
                ("tagged = node('tag.py', said)\nleft = node('identity.py', tagged['red'])",
                 'left takes tagged["red"], but tag.py has no output named "red". Its outputs are green.'),
                ("plain = node('identity.py', said)\nleft = node('identity.py', plain['red'])",
                 'left takes plain["red"], but identity.py has no output named "red". It has one plain output. '
                 "Remove the name from the wire."),
                ("end = node('end.py', said)\nleft = node('identity.py', end)",
                 "left takes end, but end.py returns None, so nothing leaves it. Remove that wire, or change what "
                 "end.py returns.")):
            with self.assertRaises(Exception) as error:
                await self.run_graph(body + "\nprocess = graph()")
            self.assertEqual(str(error.exception), message)

    async def test_any_annotated_type_is_a_wire_and_the_next_node_receives_that_value(self):
        self.write("count.py", "def process(said: str) -> int: return len(said)")
        self.write("big.py", "def process(count: int) -> bool: return count > 3")
        self.write("half.py", "def process(count: float) -> float: return count / 2")
        self.write("say.py", "def process(big: bool, half: float, said: Transcript) -> str:\n"
                             "    return f'{said.text} is big={big}, half={half}'")
        result = await self.run_graph("""count = node('count.py', said)
big = node('big.py', count)
half = node('half.py', count)
say = node('say.py', big, half, said)
deliver = paste(say)
process = graph()""")
        self.assertEqual(result.delivery, "speech is big=True, half=3.0")
        seen = {e["name"]: (e["text"], e["data"]) for e in result.events if e["state"] == "value"}
        self.assertEqual((seen["count"], seen["big"], seen["say"]), ((None, {"value": 6}), (None, {"value": True}),
                                                                    ("speech is big=True, half=3.0", {})))

    async def test_her_own_class_travels_as_it_is_and_each_receiver_gets_its_own_copy(self):
        self.write("make.py", "class Note:\n    def __init__(self, words): self.words = [words]\n"
                              "def process(said: str) -> Note: return Note(said)")
        self.write("add.py", "def process(note: 'Note') -> str:\n    note.words.append('x')\n    return ' '.join(note.words)")
        result = await self.run_graph("note = node('make.py', said)\na = node('add.py', note)\nb = node('add.py', note)\n"
                                      "process = graph(a, b)")
        self.assertEqual([v.text for v in result.values], ["speech x", "speech x"])

    async def test_a_wire_is_checked_against_the_parameter_before_anything_runs(self):
        self.write("count.py", "import pathlib\ndef process(said: str) -> int:\n    pathlib.Path('ran').write_text('x')\n    return len(said)")
        self.write("shout.py", "def process(said: str) -> str: return said.upper()")
        self.write("many.py", "def process(all: list[str]) -> str: return '/'.join(all)")
        self.write("wrong.py", "def process(all: str) -> str: return all")
        cases = (
            ("count = node('count.py', said)\nloud = node('shout.py', count)",
             "loud: count sends int, but shout.py takes said: str. Change one of the two types, or put a node between them."),
            ("count = node('count.py', said)\ndeliver = paste(count)",
             "deliver pastes text, but count sends int. Return str from count.py, or put a node between them that makes text of it."),
            ("loud = node('shout.py', said)\nboth = node('wrong.py', loud, said, when='all')",
             'both runs when="all", so wrong.py receives every arrival at once. Write all: list[str], or all: Transcript '
             "to read them from all.inputs."))
        for body, message in cases:
            with self.assertRaises(Exception) as error:
                await self.run_graph(body + "\nprocess = graph()")
            self.assertEqual(str(error.exception), message)
            self.assertFalse((self.root / "ran").exists())
        joined = await self.run_graph("loud = node('shout.py', said)\nboth = node('many.py', loud, said, when='all')\nprocess = graph(both)")
        self.assertEqual(joined.values[0].text, "SPEECH/speech")

    async def test_what_a_node_returns_has_to_match_its_first_line(self):
        cases = {
            "def process(v): return v":
                'bad.py: process has no return type. Write what it returns before the colon, such as "-> str", or '
                '"-> None" when nothing leaves this node.',
            "def process(v) -> None: return v":
                "bad.py: process is declared -> None but returned a value. Write -> Transcript to let it flow on.",
            "def process(v) -> Transcript: return v.text":
                "bad.py: process is declared -> Transcript but returned str. Return that, or write -> str.",
            "class Reply:\n    text = 'x'\ndef process(v) -> str: return Reply()":
                "bad.py: process is declared -> str but returned Reply. Return its .text.",
            "def process(v) -> bool: return 0.5":
                "bad.py: process is declared -> bool but returned float. Return that, or write -> float.",
        }
        for source_text, message in cases.items():
            self.engine = Runtime(self.root, trace=True)
            self.write("bad.py", source_text)
            with self.assertRaises(Exception) as error:
                await self.run_graph("bad = node('bad.py', said)\nprocess = graph()")
            found = error.exception
            while isinstance(found, BaseExceptionGroup):
                found = found.exceptions[0]
            self.assertEqual(str(found), message)

    async def test_a_node_that_returns_none_is_terminal_and_the_graph_goes_on(self):
        self.write("log.py", "seen = []\ndef process(v: 'Transcript') -> None:\n    seen.append(v.text)")
        result = await self.run_graph("log = node('log.py', said)\nkept = node('identity.py', said)\n"
                                      "deliver = paste(kept)\nprocess = graph()")
        self.assertEqual((result.delivery, [v.origin for v in result.values]), ("speech", ["deliver"]))

    async def test_a_node_takes_its_wires_in_the_same_call_or_in_a_second_one(self):
        one = "kept = node('identity.py', said)\nboth = node('identity.py', kept, when='serial')\ndeliver = paste(both)\nprocess = graph()"
        two = "kept = node('identity.py')(said)\nboth = node('identity.py', when='serial')(kept)\ndeliver = paste(both)\nprocess = graph()"
        self.assertEqual(read(self.graph(one).read_text()).diagram, read(self.graph(two).read_text()).diagram)
        self.assertEqual((await self.run_graph(two)).delivery, "speech")
        for line in ("n = node('identity.py')()", "n = node()(said)", "n = paste()(said)", "n = node('identity.py', said)(said)"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                read(HEADER + f"said = source()\n{line}\nprocess = graph()\n" + FOOTER)

    async def test_empty_text_flows_on_and_only_none_sends_nothing(self):
        self.write("empty.py", "def process(v) -> Transcript: return v.with_text('')")
        self.write("nothing.py", "def process(v) -> Transcript | None: return None")
        self.write("mark.py", "def process(v) -> Transcript: return v.with_text('[' + v.text + ']')")
        flows = await self.run_graph("a = node('empty.py', said)\nb = node('mark.py', a)\nprocess = graph()")
        self.assertEqual([v.text for v in flows.values], ["[]"])
        stops = await self.run_graph("a = node('nothing.py', said)\nb = node('mark.py', a)\nprocess = graph()")
        self.assertEqual(stops.values, ())

    async def test_several_parameters_take_one_wire_each_in_order(self):
        self.write("upper.py", "def process(v) -> Transcript: return v.map(str.upper)")
        self.write("nothing.py", "def process(v) -> Transcript | None: return None")
        self.write("join.py", """from gruve.post import Transcript
def process(said: Transcript, loud: Transcript, hint: Transcript | None) -> Transcript:
    return said.with_text(f"{said.text}+{loud.text}+{hint.text if hint else 'no hint'}")""")
        result = await self.run_graph("""loud = node('upper.py', said)
quiet = node('nothing.py', said)
both = node('join.py', said, loud, quiet)
process = graph(both)""")
        self.assertEqual([v.text for v in result.values], ["speech+SPEECH+no hint"])
        self.assertEqual([i.origin for i in result.values[0].inputs], ["said", "loud"])
        with self.assertRaises(Exception) as error:
            await self.run_graph("both = node('join.py', said)\nprocess = graph(both)")
        self.assertEqual(str(error.exception), "both: join.py has 3 parameters (said, loud, hint) and 1 wire. "
                                               "Connect one wire for each parameter, in that order.")
        self.write("twice.py", "from collections.abc import Iterator\ndef process(v) -> Iterator[Transcript]:\n    yield v\n    yield v")
        with self.assertRaises(Exception) as error:
            await self.run_graph("two = node('twice.py', said)\nquiet = node('nothing.py', said)\n"
                                 "both = node('join.py', said, two, quiet)\nprocess = graph(both)")
        found = error.exception
        while isinstance(found, BaseExceptionGroup):
            found = found.exceptions[0]
        self.assertIn("both: 2 values arrived for the parameter loud, and a parameter takes one.", str(found))

    async def test_nested_graph_reused_in_one_interpreter_with_distinct_values(self):
        self.write("detail.py", "import os\ndef process(v) -> Transcript: return v.with_data(pid=os.getpid()).map(str.upper)")
        self.graph("accent = node('../detail.py', said)\nprocess = graph(accent)", "nested/main.graph.py")
        result = await self.run_graph("""slow = node('wait.py', said)
a = node('nested/main.graph.py', said)
b = node('nested/main.graph.py', slow)
deliver = paste(a)
process = graph(deliver, b)""")
        import os
        self.assertEqual([v.text for v in result.values], ["SPEECH", "LATE"])
        self.assertEqual({v.data["pid"] for v in result.values}, {os.getpid()})
        self.assertEqual(result.delivery, "SPEECH")
        self.assertIn("a/accent", [e["name"] for e in result.events])
        self.assertIn("b/accent", [e["name"] for e in result.events])
        self.assertIn("b/accent", [v.origin for v in result.values[1].history()])

    async def test_double_paste_rejected_and_no_effect_on_terminal(self):
        with self.assertRaises(ExceptionGroup):
            await self.run_graph("a = paste(said)\nb = paste(said)\nprocess = graph(a, b)")
        path = self.graph("a = paste(said)\nprocess = graph(a)", "runner.py")
        out = subprocess.run([sys.executable, "-BP", path], input="test", text=True, capture_output=True, timeout=5)
        self.assertEqual((out.returncode, out.stdout), (0, "test\n"), out.stderr)

    async def test_cycle_across_files_directory_escape_and_a_graph_under_another_name_fail(self):
        self.graph("accent = node('identity.py', said)\nprocess = graph(accent)", "inner.py")
        for other in ("main.graph.py", "../outside.py", "inner.py"):
            with self.assertRaises(ExceptionGroup):
                await self.engine.evaluate(self.graph(f"out = node('{other}', said)\nprocess = graph(out)"), Transcript("x"))
