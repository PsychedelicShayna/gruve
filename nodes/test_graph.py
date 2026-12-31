"""The graph model, the code it is written as, and a run, without the network, a key or a display."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ..post.stand_in import StandIn
from . import Method, Provider, compiler, mine, presets, store, types
from .code import HEAD, check, load, same, write
from .graph import INTO, Graph, Link, Param, Result, accepts, resolve
from .run import Host, host, start
from .spec import INPUT, NodeProblem

TURNS = "list[dict[str, str]]"
COCONUT = unittest.skipIf(compiler.interpreter() is None, "Coconut is not installed")


class Types(unittest.TestCase):
    def test_a_wire_fits_by_what_is_inside(self):
        for sent, wanted, expected in (
                ("str", "str", "YES"), (TURNS, TURNS, "YES"), (TURNS, "list[Any]", "YES"), (TURNS, "list[int]", "NO"),
                (TURNS, "str", "NO"), ("str", "str | None", "YES"), ("str | None", "str", "MAYBE"), ("int", "float", "YES"),
                ("dict[str, str]", "list[Any] | dict[str, Any]", "YES")):
            self.assertEqual(types.fits(sent, wanted, {}).name, expected, f"{sent} into {wanted}")


class Drawing(unittest.TestCase):
    def setUp(self):
        self.specs = store.catalogue()
        self.graph = Graph()

    def add(self, kind, **values):
        self.graph, name = self.graph.add(self.specs[kind], values=values)
        return name

    def wire(self, box, port, target, key):
        verdict, why = accepts(self.graph, Link(box, port), target, key, self.specs)
        self.assertTrue(verdict, why)
        self.graph = self.graph.connect(Link(box, port), target, key, self.specs)

    def example(self):
        """The conversation from the brief: load, append, ask, append, save and paste."""
        loaded, asked = self.add("load_json", file="conversation.json"), self.add("append_user")
        self.wire(loaded, self.graph.outputs(loaded, self.specs)[0].key, asked, "conversation")
        self.wire(INTO, "transcript", asked, "text")
        provider, reply = self.add("endpoint", provider=Provider.ANTHROPIC, model="claude-opus-5-6"), self.add("request")
        out = lambda name, index=0: self.graph.outputs(name, self.specs)[index].key
        self.wire(provider, out(provider), reply, "endpoint")
        self.wire(asked, out(asked), reply, "conversation")
        self.graph = self.graph.pass_on(reply, "conversation", True, self.specs)
        extended = self.add("append")
        self.wire(reply, "conversation", extended, self.graph.sockets(extended, self.specs)[0].key)
        self.wire(reply, out(reply), extended, "item_1")
        self.graph = self.graph.pass_on(extended, "item_1", True, self.specs)
        saved, said, pasted = self.add("save_json", file="conversation.json", indent=4), self.add("get_field"), \
            self.add("paste", method=Method.CTRL_SHIFT_V)
        self.wire(extended, out(extended), saved, self.graph.sockets(saved, self.specs)[0].key)
        self.wire(extended, "item_1", said, self.graph.sockets(said, self.specs)[0].key)
        self.wire(said, out(said), pasted, self.graph.sockets(pasted, self.specs)[0].key)
        return self.graph

    def test_a_wire_that_does_not_fit_is_refused_with_a_reason(self):
        loaded, pasted = self.add("load_json"), self.add("paste")
        out, into = self.graph.outputs(loaded, self.specs)[0].key, self.graph.sockets(pasted, self.specs)[0].key
        verdict, why = accepts(self.graph, Link(loaded, out), pasted, into, self.specs)
        self.assertFalse(verdict)
        self.assertIn(TURNS, why)
        self.assertIn("str", why)

    def test_a_property_becomes_a_socket_and_a_value_again(self):
        said = self.add("get_field", field="content")
        count = len(self.graph.sockets(said, self.specs))
        self.graph = self.graph.set(said, "field", INPUT, self.specs)
        self.assertEqual(len(self.graph.sockets(said, self.specs)), count + 1)
        name = self.add("text", value="content")
        self.wire(name, self.graph.outputs(name, self.specs)[0].key, said, "field")
        self.graph = self.graph.set(said, "field", "content", self.specs)
        self.assertEqual(len(self.graph.sockets(said, self.specs)), count)
        self.assertEqual(self.graph.names[said].values["field"], "content")

    def test_a_property_that_is_a_value_again_only_stops_what_it_passed_on(self):
        given = self.add("data")  # Its property and its output have the same name.
        self.graph = self.graph.set(given, "value", INPUT, self.specs).pass_on(given, "value", True, self.specs)
        self.assertEqual([out.key for out in self.graph.outputs(given, self.specs)], ["value", "value_in"])
        self.graph = self.graph.set_results([Result("made", Link(given, "value")), Result("kept", Link(given, "value_in"))])
        for graph in (self.graph.set(given, "value", "abc", self.specs), self.graph.pass_on(given, "value", False, self.specs)):
            self.assertEqual([item.link for item in graph.results], [Link(given, "value"), None])
            self.assertEqual(graph.names[given].keep, ())

    def test_a_wire_that_breaks_a_node_further_on_is_refused(self):
        """A generic node hands on what it is given, so a new wire can spoil one that is already there."""
        listed, pasted = self.add("append"), self.add("save_json")
        self.wire(listed, self.graph.outputs(listed, self.specs)[0].key, pasted, self.graph.sockets(pasted, self.specs)[0].key)
        words = self.add("text", value="x")
        verdict, _ = accepts(self.graph, Link(words, self.graph.outputs(words, self.specs)[0].key), listed,
                             self.graph.sockets(listed, self.specs)[0].key, self.specs)
        self.assertFalse(verdict)

    def test_a_node_cannot_feed_itself(self):
        a, b = self.add("strip"), self.add("strip")
        into, out = self.graph.sockets(a, self.specs)[0].key, self.graph.outputs(a, self.specs)[0].key
        self.wire(a, out, b, into)
        self.assertFalse(accepts(self.graph, Link(b, out), a, into, self.specs)[0])

    def test_removing_and_renaming_keep_the_other_wires(self):
        graph = self.example()
        self.assertEqual(resolve(graph, self.specs).problems, {})
        wires = len(list(graph.links()))
        name = next(box.name for box in graph.boxes if box.type == "request")
        renamed = graph.rename(name, "answer")
        self.assertEqual(len(list(renamed.links())), wires)
        self.assertIn("answer", {link.box for link, _, _ in renamed.links()})
        self.assertNotIn("answer", {link.box for link, _, _ in renamed.remove("answer").links()})

    @COCONUT
    def test_a_graph_is_readable_code_and_opens_again_unchanged(self):
        graph = self.example()
        text = write(graph, self.specs)
        self.assertIn("|>", text)
        again = load(compiler.compiled(text, "main.graph.coco"))
        self.assertTrue(same(graph, again.graph))
        self.assertEqual(write(again.graph, again.specs), text)

    @COCONUT
    def test_a_property_that_was_set_and_then_wired_opens_again(self):
        said, name = self.add("get_field", field="content"), self.add("text", value="content")
        self.graph = self.graph.set(said, "field", INPUT, self.specs)
        self.wire(name, self.graph.outputs(name, self.specs)[0].key, said, "field")
        self.wire_object(said)
        again = load(compiler.compiled(write(self.graph, self.specs), "main.graph.coco"))
        self.assertTrue(same(self.graph, again.graph))

    def wire_object(self, said):
        turn = self.add("data", value={"content": "hi"})
        self.graph = self.graph.connect(Link(turn, self.graph.outputs(turn, self.specs)[0].key), said,
                                        self.graph.sockets(said, self.specs)[0].key, self.specs)

    @COCONUT
    def test_a_plain_value_beside_a_wire_becomes_a_value_node(self):
        text = "from gruve.nodes import *\n\n\n@node\ndef process(transcript: str | None) -> None:\n" \
               "    said = or_else(transcript, \"calm\")\n    said |> paste\n"
        flow = load(compiler.compiled(text, "main.graph.coco"))
        self.assertEqual(sorted(box.type for box in flow.graph.boxes), ["or_else", "paste", "text"])
        self.assertEqual(resolve(flow.graph, flow.specs).problems, {})

    @COCONUT
    def test_pastes_on_separate_branches_keep_the_order_of_the_graph(self):
        text = "from gruve.nodes import *\n\n\n@node\ndef process(transcript: str) -> None:\n" \
               "    slow = transcript |> wait$(seconds=0.05)\n    slow |> paste$(method=Method.TYPE)\n" \
               "    transcript |> paste$(method=Method.CTRL_V)\n"
        flow = load(compiler.compiled(text, "main.graph.coco"))
        run = Host()

        async def go():
            host.set(run)
            return await start(flow, {"transcript": "hey"})

        asyncio.run(go())
        self.assertEqual([p.method for p in run.pastes], ["type", "ctrl-v"])

    @COCONUT
    def test_an_input_kept_by_a_race_is_a_value(self):
        text = "from gruve.nodes import *\n\n\n@node\ndef process(transcript: str) -> None:\n" \
               "    won = (transcript, transcript) |*> fastest$(keep=\"answer_1\")\n    won.answer_1 |?> paste\n"
        flow = load(compiler.compiled(text, "main.graph.coco"))
        run = Host()

        async def go():
            host.set(run)
            return await start(flow, {"transcript": "hey"})

        asyncio.run(go())
        self.assertEqual([p.text for p in run.pastes], ["hey"])

    @COCONUT
    def test_a_wire_that_may_be_empty_opens_again(self):
        """The installed Coconut writes this as a lambda, which the reader has to allow."""
        self.graph = Graph(params=(Param("transcript", "str | None"),))
        clean, pasted = self.add("strip"), self.add("paste")
        self.wire(INTO, "transcript", clean, self.graph.sockets(clean, self.specs)[0].key)
        self.wire(clean, self.graph.outputs(clean, self.specs)[0].key, pasted, self.graph.sockets(pasted, self.specs)[0].key)
        self.assertTrue(resolve(self.graph, self.specs).maybe)
        text = write(self.graph, self.specs)
        self.assertTrue(same(self.graph, load(compiler.compiled(text, "main.graph.coco")).graph))

    def test_a_file_that_does_more_than_call_nodes_is_not_opened(self):
        for line in ("import os", "x = open('a')\nfor y in x: pass", "().__class__", "while True: pass"):
            with self.assertRaises(NodeProblem):
                check(line)

    @COCONUT
    def test_the_conversation_runs_and_both_endings_happen(self):
        graph = self.example()
        flow = load(compiler.compiled(write(graph, self.specs), "main.graph.coco"))
        with tempfile.TemporaryDirectory() as folder, StandIn(answer="Hello Shayna."), \
                patch.dict("os.environ", ANTHROPIC_API_KEY="stand-in"):
            file = Path(folder) / "conversation.json"
            file.write_text(json.dumps([{"role": "user", "content": "before"}, {"role": "assistant", "content": "yes"}]))
            run = Host(folder=Path(folder))

            async def go():
                host.set(run)
                return await start(flow, {"transcript": "Good evening."})

            self.assertEqual(asyncio.run(go()), {})
            turns = json.loads(file.read_text())
        self.assertEqual([(t["role"], t["content"]) for t in turns[2:]],
                         [("user", "Good evening."), ("assistant", "Hello Shayna.")])
        self.assertEqual([(p.text, p.method) for p in run.pastes], [("Hello Shayna.", "ctrl-shift-v")])


@COCONUT
class Library(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        mine.use(self.root / "nodes")
        self.addCleanup(setattr, mine, "_folder", None)

    def make(self, name, kind, *outputs):
        """A node of your own around one other node, with these outputs."""
        specs = store.catalogue()
        doc = store.create_node(name)
        graph, box = doc.graph.add(specs[kind])
        graph = graph.connect(Link(INTO, "text"), box, graph.sockets(box, specs)[0].key, specs)
        ports = [out.key for out in graph.outputs(box, specs)]
        graph = graph.set_results([Result(out, Link(box, ports[index]) if index < len(ports) else Link(INTO, "text"))
                                   for index, out in enumerate(outputs)])
        doc.graph, doc.specs = graph, specs
        store.save(doc)
        return doc

    def test_nodes_inside_nodes_inside_nodes(self):
        self.make("tidy", "strip", "clean", "original")
        self.make("middle", "tidy", "clean", "original")
        self.make("outer", "middle", "final", "first")
        made = asyncio.run(mine.find("outer")("  hey  "))
        self.assertEqual(made, {"final": "hey", "first": "  hey  "})
        self.assertEqual(set(mine.uses(mine.find("outer"))), {"tidy", "middle"})
        self.assertEqual(mine.users("tidy"), ["middle"])

    def test_a_node_cannot_contain_itself(self):
        self.make("tidy", "strip", "clean")
        self.make("middle", "tidy", "clean")
        doc = store.open_graph(self.root / "nodes/tidy.coco")
        doc.graph, box = doc.graph.add(doc.specs["middle"])
        doc.graph = doc.graph.connect(Link(INTO, "text"), box, "text", doc.specs)
        with self.assertRaisesRegex(NodeProblem, "contains itself"):
            store.save(doc)

    @COCONUT
    def test_an_endpoint_can_be_given_to_a_node_of_your_own(self):
        doc = store.create_node("answer")
        doc.graph = doc.graph.set_params([Param("text"), Param("endpoint", "Endpoint")])
        doc.graph, box = doc.graph.add(doc.specs["ask"])
        doc.graph = doc.graph.connect(Link(INTO, "endpoint"), box, "endpoint", doc.specs)
        doc.graph = doc.graph.connect(Link(INTO, "text"), box, "text", doc.specs)
        self.assertTrue(same(doc.graph, store.open_graph(store.save(doc)).graph))

    def test_a_change_inside_is_seen_outside(self):
        self.make("tidy", "strip", "clean")
        self.make("middle", "tidy", "clean")
        self.assertEqual(asyncio.run(mine.find("middle")(" a ")), {"clean": "a"})
        specs = store.catalogue()
        doc = store.open_graph(self.root / "nodes/tidy.coco")
        doc.graph = doc.graph.set_results([Result("clean", Link(INTO, "text"))])
        store.save(doc)
        self.assertEqual(asyncio.run(mine.find("middle")(" a ")), {"clean": " a "})
        self.assertIn("tidy", specs)

    def test_nesting_has_no_limit(self):
        self.make("n0", "strip", "clean")
        for depth in range(1, 40):
            self.make(f"n{depth}", f"n{depth - 1}", "clean")
        self.assertEqual(asyncio.run(mine.find("n39")("  deep  ")), {"clean": "deep"})

    def test_a_graph_opens_without_a_node_that_is_gone_and_does_not_run(self):
        self.make("tidy", "strip", "clean", "original")
        doc = store.create(self.root, "journal")
        doc.graph, box = doc.graph.add(doc.specs["tidy"])
        doc.graph, end = doc.graph.add(doc.specs["paste"])
        doc.graph = doc.graph.connect(Link(INTO, "transcript"), box, "text", doc.specs).connect(Link(box, "original"), end, "content", doc.specs)
        store.save(doc)
        self.assertEqual(store.users(self.root, "tidy"), ["journal"])
        source, kept = self.root / "nodes/tidy.coco", {}
        for path in (source, source.with_suffix(".py")):
            kept[path] = path.read_text()
            path.unlink()
        lost = store.open_graph(doc.path)
        self.assertIn("no node named tidy", store.problems(lost)[box, ""])
        self.assertEqual(lost.graph.names[end].wires, (Link(box, "original"),))
        store.save(lost)  # The rest of the work can still be saved, and it still says what is missing.
        with self.assertRaisesRegex(NodeProblem, "no node named tidy"):
            load(doc.path.with_suffix(".py").read_text(), doc.path)
        for path, text in kept.items():
            path.write_text(text)
        back = store.open_graph(doc.path)
        self.assertTrue(same(back.graph, doc.graph))
        self.assertEqual(store.problems(back), {})

    def test_a_node_that_is_gone_keeps_what_it_passed_on(self):
        self.make("tidy", "strip", "clean")
        both = store.create_node("both")
        both.graph = both.graph.set_params([Param("left"), Param("right")]).set_results([Result("one", Link(INTO, "left"))])
        store.save(both)
        doc = store.create(self.root / "presets", "journal")
        doc.specs = specs = store.catalogue()
        graph = doc.graph
        for kind, key, out in (("tidy", "text", "clean"), ("both", "right", "one")):
            graph, box = graph.add(specs[kind])
            graph = graph.connect(Link(INTO, "transcript"), box, key, specs).pass_on(box, key, True, specs)
            for port in (out, key):
                graph, end = graph.add(specs["paste"])
                graph = graph.connect(Link(box, port), end, "content", specs)
        doc.graph = graph
        store.save(doc)
        kept = {path: path.read_text() for path in (self.root / "nodes").iterdir()}
        for path in kept:
            path.unlink()
        lost = store.open_graph(doc.path)
        store.save(lost)
        self.assertEqual(lost.text, doc.text)
        for path, text in kept.items():
            path.write_text(text)
        self.assertTrue(same(store.open_graph(doc.path).graph, doc.graph))
        self.assertTrue(same(lost.graph.follow(lost.specs, store.catalogue()), doc.graph))  # It came back while the graph was open.

    def test_a_graph_opens_when_a_node_inside_lost_what_it_used(self):
        self.make("tidy", "strip", "clean", "original")
        self.make("middle", "tidy", "clean", "original")
        inner = store.open_graph(self.root / "nodes/tidy.coco")
        inner.graph = inner.graph.set_results(inner.graph.results[:1])
        store.save(inner)
        doc = store.open_graph(self.root / "nodes/middle.coco")
        self.assertIn("no longer has an output named original", " ".join(store.problems(doc).values()))
        with self.assertRaises(NodeProblem):
            mine.find("middle")

    def test_wires_follow_a_node_whose_inputs_change(self):
        self.make("tidy", "strip", "clean")
        doc = self.make("middle", "tidy", "clean")
        before = store.catalogue()
        inner = store.open_graph(self.root / "nodes/tidy.coco")
        inner.graph = inner.graph.set_params([Param("first", "str | None"), *inner.graph.params])
        store.save(inner)
        after = store.catalogue()
        box = doc.graph.boxes[0].name
        self.assertEqual(doc.graph.follow(before, after).names[box].wires, (None, Link(INTO, "text")))

    def test_a_closed_graph_keeps_its_wires_when_a_node_inside_changes(self):
        pair = store.create_node("pair")
        graph = pair.graph.set_params([Param("left"), Param("right")])
        both = pair.graph = graph.set_results([Result("first", Link(INTO, "left")), Result("second", Link(INTO, "right"))])
        store.save(pair)
        doc = store.create(self.root / "presets", "uses_pair")
        doc.specs = store.catalogue()
        graph, text = doc.graph.add(doc.specs["text"], values={"value": "B"})
        graph, used = graph.add(doc.specs["pair"])
        graph = graph.connect(Link(INTO, "transcript"), used, "left", doc.specs).connect(Link(text, "text"), used, "right", doc.specs)
        graph, one = graph.add(doc.specs["paste"])
        graph, two = graph.add(doc.specs["paste"])
        doc.graph = graph.connect(Link(used, "first"), one, "content", doc.specs) \
            .connect(Link(used, "second"), two, "content", doc.specs)
        store.save(doc)
        again = store.open_graph(doc.path)
        self.assertTrue(same(again.graph, doc.graph))
        self.assertIn("pair(left=transcript, right=words)", doc.text)

        def wires(box):
            now = store.open_graph(doc.path)
            return {s.key: s.link and s.link.port for s in now.graph.sockets(box, now.specs)}, store.problems(now)
        pair.graph = both.set_params(both.params[1:]).set_results(both.results[1:])
        store.save(pair)
        self.assertEqual(wires(used)[0], {"right": "text"})  # And not the transcript, which was the first one before.
        self.assertIn((one, "content"), wires(one)[1])
        self.assertNotIn((two, "content"), wires(two)[1])
        with self.assertRaisesRegex(NodeProblem, "left"):
            load(doc.path.with_suffix(".py").read_text(), doc.path)

    def test_saving_keeps_the_order_in_which_a_graph_pastes(self):
        said = store.create_node("announce")
        graph, end = said.graph.add(said.specs["paste"])
        said.graph = graph.connect(Link(INTO, "text"), end, "content", said.specs).set_results([Result("same", Link(INTO, "text"))])
        store.save(said)
        doc = store.create(self.root / "presets", "order")
        doc.specs = specs = store.catalogue()
        graph, first = doc.graph.add(specs["announce"])
        graph, words = graph.add(specs["text"], values={"value": "B"})
        graph, second = graph.add(specs["paste"])
        graph, last = graph.add(specs["strip"])  # It reads the first node, and stands after the paste.
        graph = graph.connect(Link(INTO, "transcript"), first, "text", specs).connect(Link(words, "text"), second, "content", specs)
        doc.graph = graph.connect(Link(first, "same"), last, "text", specs)
        store.save(doc)
        again = store.open_graph(doc.path)
        self.assertTrue(same(again.graph, doc.graph))
        for flow in (load(store.python(doc)), load(store.python(again))):
            run = Host()
            token = host.set(run)
            asyncio.run(start(flow, {"transcript": "A"}))
            host.reset(token)
            self.assertEqual([item.text for item in run.pastes], ["A", "B"])

    def test_inputs_may_be_added_in_any_order(self):
        doc = store.create_node("greet")
        named = [Param("mood", "str", "calm", setting=True), Param("title", "str", "Dr"), Param("maybe", "str | None"), Param("name")]
        doc.graph = doc.graph.set_params(named)
        self.assertEqual([item.name for item in doc.graph.params], ["maybe", "name", "title", "mood"])
        doc.graph = doc.graph.set_results([Result("name", Link(INTO, "name"))])
        store.save(doc)
        self.assertTrue(same(store.open_graph(doc.path).graph, doc.graph))
        self.assertEqual(asyncio.run(mine.find("greet")(None, "Ada")), {"name": "Ada"})

    def test_a_call_with_too_many_wires_opens_with_empty_sockets(self):
        self.make("tidy", "strip", "clean")
        doc = store.create(self.root / "presets", "hand_written")
        doc.path.write_text(HEAD + "\nfrom gruve.nodes.mine import tidy\n\n\n@node\ndef process(transcript: str) -> None:\n"
                            "    (transcript, 'B') |*> tidy |> paste\n")
        now = store.open_graph(doc.path)
        self.assertIn(("tidy_1", "text"), store.problems(now))

    def test_some_boxes_become_one_node_and_the_result_is_the_same(self):
        specs = store.catalogue()
        graph, one = Graph("shout", params=(Param("text"),)).add(specs["strip"])
        graph, two = graph.add(specs["change_case"])
        graph, end = graph.add(specs["length"])
        graph = graph.connect(Link(INTO, "text"), one, "text", specs)
        graph = graph.connect(Link(one, "text"), two, "text", specs).connect(Link(two, "text"), end, "text", specs)
        inner, given, used = graph.pack([one, two], "both", resolve(graph, specs))
        store.save(store.Document(self.root / "nodes/both.coco", inner, specs))
        specs = store.catalogue()
        made, fresh = graph.swap([one, two], specs["both"], given, used)
        self.assertEqual({box.type for box in made.boxes}, {"both", "length"})
        self.assertEqual(resolve(made, specs).problems, {})
        self.assertEqual(made.names[end].wires[0].box, fresh)

    def test_boxes_with_another_between_them_do_not_become_one_node(self):
        specs = store.catalogue()
        graph, one = Graph("chain", params=(Param("text"),)).add(specs["strip"])
        graph, two = graph.add(specs["change_case"])
        graph, end = graph.add(specs["length"])
        graph = graph.connect(Link(INTO, "text"), one, "text", specs)
        graph = graph.connect(Link(one, "text"), two, "text", specs).connect(Link(two, "text"), end, "text", specs)
        with self.assertRaisesRegex(NodeProblem, f"{two} stands between"):
            graph.pack([one, end], "both", resolve(graph, specs))
        self.assertEqual(len(graph.pack([two, end], "both", resolve(graph, specs))[0].boxes), 2)

    def test_a_preset_keeps_values_choices_and_which_properties_are_inputs(self):
        spec = store.catalogue()["paste"]
        presets.save("paste", "Terminal", {"method": Method.CTRL_SHIFT_V})
        self.assertEqual(presets.load(spec, "Terminal"), {"method": Method.CTRL_SHIFT_V})
        presets.save("paste", "Wired", {"method": INPUT, "gone": 3})
        self.assertEqual(presets.load(spec, "Wired"), {"method": INPUT})
        self.assertEqual(presets.names("paste"), ["Terminal", "Wired"])
        for value in ({"input": True}, {"choice": "CTRL_V"}, {"values": {}, "inputs": ["value"]}, None):  # Data stays data.
            presets.save("data", "Odd", {"value": value})
            self.assertEqual(presets.load(store.catalogue()["data"], "Odd"), {"value": value})
        presets.forget("paste", "Terminal")
        self.assertEqual(presets.names("paste"), ["Wired"])

    def test_a_type_that_comes_in_over_a_wire_is_checked(self):
        specs, file = store.catalogue(), self.root / "thing.json"
        file.write_text('{"a": 1}')
        doc = store.create_node("read")
        graph, kind = doc.graph.add(specs["text"], values={"value": "list[str]"})
        graph, box = graph.add(specs["load_json"], values={"file": str(file), "type": INPUT})
        graph = graph.set(box, "type", INPUT, specs)
        graph = graph.connect(Link(kind, "text"), box, "type", specs).set_results([Result("found", Link(box, "value"))])
        doc.graph = graph
        store.save(doc)
        with self.assertRaisesRegex(NodeProblem, "declared as"):
            asyncio.run(mine.find("read")("x"))

    def test_an_input_may_have_the_name_of_a_node_inside(self):
        self.make("tidy", "strip", "clean")
        doc = store.create_node("greet")
        doc.graph = doc.graph.set_params([Param("text"), Param("tidy")])
        graph, hello = doc.graph.add(doc.specs["text"], values={"value": "Hello "})
        graph, joined = graph.add(doc.specs["join"])
        graph, cleaned = graph.add(doc.specs["tidy"])
        graph = graph.connect(Link(INTO, "tidy"), cleaned, "text", doc.specs)
        graph = graph.connect(Link(hello, "text"), joined, graph.sockets(joined, doc.specs)[0].key, doc.specs)
        graph = graph.connect(Link(cleaned, "clean"), joined, graph.sockets(joined, doc.specs)[1].key, doc.specs)
        doc.graph = graph.set_results([Result("greeting", Link(joined, "text"))])
        store.save(doc)
        self.assertIn('nodes.text(', doc.text)
        self.assertTrue(same(store.open_graph(doc.path).graph, doc.graph))
        self.assertIn("you", asyncio.run(mine.find("greet")("x", " you "))["greeting"])

    def test_a_node_runs_for_every_item_of_a_list(self):
        self.make("tidy", "strip", "clean")
        doc = store.create_node("lines")
        graph, parts = doc.graph.add(doc.specs["split"])
        graph, each = graph.add(doc.specs["for_each"], values={"node": "tidy"})
        graph, joined = graph.add(doc.specs["join_items"], values={"separator": "+"})
        graph = graph.connect(Link(INTO, "text"), parts, "text", doc.specs)
        graph = graph.connect(Link(parts, graph.outputs(parts, doc.specs)[0].key), each, "items", doc.specs)
        graph = graph.connect(Link(each, "items"), joined, "items", doc.specs)
        doc.graph = graph.set_results([Result("all", Link(joined, "text"))])
        store.save(doc)
        self.assertIn("for_each$(node=tidy)", doc.text)  # The node itself, as a function is given to a function.
        self.assertIn("from gruve.nodes.mine import tidy", doc.text)
        self.assertTrue(same(store.open_graph(doc.path).graph, doc.graph))
        self.assertEqual(asyncio.run(mine.find("lines")(" a \n\n b\n\nc ")), {"all": "a+b+c"})
        self.assertEqual(mine.users("tidy"), ["lines"])
        graph = doc.graph.set(each, "node", "nobody", doc.specs)
        self.assertIn("no node named nobody", resolve(graph, doc.specs).problems[each, "node"])

    def test_an_input_without_a_wire_has_the_value_from_the_function(self):
        (self.root / "nodes").mkdir()
        (self.root / "nodes/greet.py").write_text(
            "def greet(title: str = 'Dr', name: str = 'Ada', end: str | None = '.', more: str | None = None) -> str:\n"
            "    return f'{title} {name}{end}{more}'\n")
        (self.root / "nodes/both.py").write_text("def both(text: str, extra: str | None) -> str:\n    return f'{text} {extra}'\n")
        specs = store.catalogue()

        def told(kind, *inputs):
            graph, box = Graph("said").add(specs[kind])
            for key in inputs:
                graph = graph.connect(Link(INTO, "transcript"), box, key, specs)
            doc = store.Document(self.root / "nodes/said.coco", graph.set_results([Result("said", Link(box, "result"))]), specs)
            store.save(doc)
            return asyncio.run(mine.find("said")("Eve"))["said"]
        self.assertEqual(told("greet", "name"), "Dr Eve.None")
        self.assertEqual(told("greet", "end"), "Dr AdaEveNone")
        self.assertEqual(told("both", "text"), "Eve None")
        each = lambda name, *items: asyncio.run(mine.known("for_each")(list(items), node=name))
        self.assertEqual(each("both", "a"), ["a None"])
        self.assertEqual(each("greet", "Mx", None), ["Mx Ada.None", "Dr Ada.None"])

    def test_a_repeated_input_is_saved_beside_several_others(self):
        (self.root / "nodes").mkdir()
        (self.root / "nodes/many.py").write_text("def many(a: str, b: str, *more: str) -> str:\n    return a + b + ''.join(more)\n")
        specs = store.catalogue()
        graph, box = Graph("said").add(specs["many"])
        graph = graph.set_count(box, 2, specs)
        for key in ("a", "b", "more_2"):
            graph = graph.connect(Link(INTO, "transcript"), box, key, specs)
        self.assertIn("(transcript, transcript, unwired, transcript) |*> many", write(graph, specs))

    def test_a_node_cannot_run_itself_for_every_item(self):
        doc = self.make("tidy", "strip", "clean")
        doc.specs = store.catalogue()
        doc.graph, each = doc.graph.add(doc.specs["for_each"], values={"node": "tidy"})
        with self.assertRaisesRegex(NodeProblem, "contains itself"):
            store.save(doc)

    def test_a_new_post_processor_starts_empty_and_keeps_its_layout(self):
        doc = store.create(self.root / "presets", "journal")
        self.assertTrue(store.is_visual(doc.path.parent))
        doc.places = {INTO: (10.0, 20.0)}
        store.save(doc)
        again = store.open_graph(doc.path)
        self.assertEqual((again.graph, again.places), (doc.graph, doc.places))
        with self.assertRaises(NodeProblem):
            store.create(self.root / "presets", "journal")


if __name__ == "__main__":
    unittest.main()
