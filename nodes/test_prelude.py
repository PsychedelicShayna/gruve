"""Every built-in node does what its sentence says, by itself and in a small graph. No network and no desktop."""
import asyncio
import builtins
from datetime import datetime
import json
import keyword
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

from . import prelude as p
from . import types
from .build import NODES, REGISTRY, node, outputs
from .run import Host, host, start
from .spec import NodeProblem
from ..post.stand_in import StandIn

TURNS = [{"role": "user", "content": "hi"}, {"role": "assistant", "content": "hello"}, {"role": "user", "content": "bye"}]


@p.primitive("Test", noun="broken_result")
def breaks(text: str) -> str:
    raise NodeProblem("It broke.")


@p.primitive("Test", noun="slow_result")
async def slowly(text: str) -> str:
    await asyncio.sleep(5)
    return text


for made_here in ("breaks", "slowly"):  # They are for these tests only.
    del REGISTRY[made_here]


class InFolder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.host = Host(folder=self.folder)
        token = host.set(self.host)
        self.addCleanup(host.reset, token)

    def refuses(self, words, call, *args, **settings):
        with self.assertRaisesRegex(NodeProblem, words):
            made = call(*args, **settings)
            if asyncio.iscoroutine(made):
                asyncio.run(made)


class Library(unittest.TestCase):
    def test_every_node_can_be_drawn_and_explained(self):
        exported = {*REGISTRY, *(item.__name__ for item in p.CHOICES)}
        nouns = [spec.noun for spec in REGISTRY.values()]
        self.assertEqual(sorted(nouns), sorted(set(nouns)))
        for id, spec in REGISTRY.items():
            with self.subTest(id):
                self.assertTrue(spec.doc and spec.title and spec.group)
                self.assertTrue(spec.doc.endswith("."))
                self.assertTrue(spec.noun.isidentifier() and not keyword.iskeyword(spec.noun))
                self.assertNotIn(spec.noun, exported)
                self.assertFalse(hasattr(builtins, id))
                self.assertTrue(0 < len(spec.source.splitlines()) < 25)
                for port in (*spec.inputs, *spec.outputs, *filter(None, [spec.several])):
                    types.parse(port.type.removeprefix("="))
                for item in spec.fields:
                    types.parse(item.type)
                    self.assertNotEqual(repr(item.default), "MISSING", item.name)

    def test_every_choice_can_be_written_in_a_graph(self):
        names = {item.__name__ for item in p.CHOICES}
        for spec in REGISTRY.values():
            for item in spec.fields:
                for choice in filter(None, item.choices):
                    self.assertIn(type(choice).__name__, names, spec.id)


class Each(InFolder):
    """Nodes that run another node."""

    def test_for_each_keeps_the_order_and_says_which_item_failed(self):
        self.assertEqual(asyncio.run(p.for_each([" a", "b "], node="strip")), ["a", "b"])
        self.assertEqual(asyncio.run(p.for_each([1, 2], 10, node="same")), [False, False])
        self.assertEqual(asyncio.run(p.for_each([], node="strip")), [])
        with self.assertRaisesRegex(NodeProblem, "Item 2: Strip: text takes str, and received int"):
            asyncio.run(p.for_each(["a", 3], node="strip"))
        with self.assertRaisesRegex(NodeProblem, "also needs"):
            asyncio.run(p.for_each(["a"], node="same"))
        with self.assertRaisesRegex(NodeProblem, "takes 1 input, and gets 2"):
            asyncio.run(p.for_each(["a"], "b", node="strip"))
        with self.assertRaisesRegex(NodeProblem, "chooses among its inputs"):
            asyncio.run(p.for_each(["a"], node="fastest"))

    def test_an_empty_item_is_passed_over(self):
        self.assertEqual(asyncio.run(p.for_each([" a", None, "b "], node="strip")), ["a", None, "b"])
        self.assertEqual(asyncio.run(p.for_each(["a", None], node="is_present")), [True, False])  # This one takes None.
        self.assertEqual(asyncio.run(p.keep_if(["a", None], node="compare_text")), {"kept": ["a"], "rest": [None]})
        self.assertEqual(asyncio.run(p.fold([[1], None, [2]], [0], node="extend")), [0, 1, 2])

    def test_keep_if_and_fold(self):
        self.assertEqual(asyncio.run(p.keep_if([1, 2, 1], 1, node="same")), {"kept": [1, 1], "rest": [2]})
        with self.assertRaisesRegex(NodeProblem, "yes or no"):
            asyncio.run(p.keep_if(["a"], node="strip"))
        self.assertEqual(asyncio.run(p.fold([[1], [2, 3]], [0], node="extend")), [0, 1, 2, 3])
        self.assertEqual(asyncio.run(p.fold([], "start", node="join")), "start")


class Ready(InFolder):
    """Built-in nodes that are made of nodes."""

    def test_ask_and_remember_keeps_the_conversation(self):
        nodes = REGISTRY
        self.assertIn("|> save_json", nodes["converse"].source)  # What the card shows is the graph as code.
        self.assertEqual([port.name for port in nodes["converse"].outputs], ["answer", "conversation"])
        with StandIn(answer=lambda request: f"You said {request.text}."):
            where = p.endpoint(model="claude-haiku-5-5")
            for count, said in enumerate(("one", "two"), 1):
                made = asyncio.run(NODES["converse"](where, said, file="talk.json"))
                self.assertEqual(made["answer"], f"You said {said}.")
                self.assertEqual(json.loads((self.folder / "talk.json").read_text()), made["conversation"])
                self.assertEqual(len(made["conversation"]), count * 2)

    def test_rewrite_and_translate_say_what_they_want(self):
        asked = []

        def answer(request):
            asked.append(request)
            return " done "
        with StandIn(answer=answer):
            where = p.endpoint(model="claude-haiku-5-5")
            self.assertEqual(asyncio.run(NODES["rewrite"](where, "helo", instructions="Fix it.")), {"text": "done"})
            self.assertEqual(asyncio.run(NODES["translate"](where, "hallo", language="Danish")), {"text": "done"})
        self.assertIn("Danish", str(vars(asked[1])))


class Texts(InFolder):
    def test_values(self):
        self.assertEqual((p.text(value="a"), p.number(value=1.5), p.whole_number(value=2), p.switch(value=False), p.data(value=[1])),
                         ("a", 1.5, 2, False, [1]))

    def test_join_and_template(self):
        self.assertEqual(p.strip("  a \n"), "a")
        self.assertEqual(p.join("a", None, "b", separator=", "), "a, b")
        self.assertEqual(p.join_items(["a", 2, 3.0], separator="-"), "a-2-3")
        self.assertEqual(p.template("x", 2.0, text="{who} {2} {1}", names="who, n"), "x 2 x")
        self.assertEqual(p.template("{2}", "b", text='{"a": {1}}'), '{"a": {2}}')
        self.refuses(r"Nothing is connected for \{3\}", p.template, "x", text="{3}")

    def test_split(self):
        self.assertEqual(p.split("a\n\nb"), ["a", "b"])
        self.assertEqual(p.split("a\n\nb", skip_empty=False), ["a", "", "b"])
        self.assertEqual(p.split("a, b", into=p.Pieces.SEPARATOR), ["a", "b"])
        self.assertEqual(p.split("One. Two?  Three", into=p.Pieces.SENTENCES), ["One.", "Two?", "Three"])
        self.assertEqual(p.split("a b\nc", into=p.Pieces.WORDS), ["a", "b", "c"])
        self.assertEqual(p.split("a\nb\n\nc", into=p.Pieces.PARAGRAPHS), ["a\nb", "c"])
        self.refuses("separator", p.split, "a", into=p.Pieces.SEPARATOR, separator="")

    def test_case_and_length(self):
        said = "don't stop. go NASA"
        self.assertEqual([p.change_case(said, to=to) for to in p.Case],
                         ["don't stop. go nasa", "DON'T STOP. GO NASA", "Don't Stop. Go NASA", "Don't stop. Go NASA"])
        self.assertEqual([p.length("a b\nc", unit=unit) for unit in p.Unit], [5, 3, 2])
        self.assertEqual((p.shorten("abcdef", limit=4), p.shorten("abc", limit=4), p.shorten("abc", limit=0)), ("abc…", "abc", ""))
        self.assertEqual((p.part("abcdef", start=2, end=3), p.part("abcdef", start=-2), p.part("abc")), ("bc", "ef", "abc"))
        self.refuses("start at 1", p.part, "abc", start=0)

    def test_find_and_replace(self):
        self.assertEqual(p.replace("a.b", find=".", by=r"\1"), r"a\1b")
        self.assertEqual(p.replace("Aa", find="a", by="x", ignore_case=True), "xx")
        self.assertEqual(p.replace("a"), "a")
        self.assertEqual(p.replace_pattern("a  b"), "a b")
        self.assertEqual(p.replace_pattern("ab", pattern="(a)(b)", by=r"\2\1"), "ba")
        self.refuses("cannot be put in", p.replace_pattern, "ab", pattern="a", by=r"\7")
        self.refuses("pattern", p.find_pattern, "a", pattern="(")
        self.assertEqual((p.find_pattern("no 42"), p.find_pattern("no"), p.find_pattern("n: 4", pattern=r"n: (\d)")), ("42", None, "4"))
        self.assertEqual(p.find_all("1 and 22"), ["1", "22"])
        self.assertEqual((p.between("a (b) c"), p.between("a (b"), p.between("a: b", start=": ", end="")), ("b", None, "b"))

    def test_tags(self):
        self.assertEqual(p.surround("a", before="<", after=">"), "<a>")
        self.assertEqual(p.unwrap_tag("so " + p.wrap_tag("a\nb", tag="answer")), "a\nb")
        self.assertEqual([p.strip_tag(text) for text in (" <transcript>\na <transcript> b\n</transcript> ", " plain ", "a <transcript>b</transcript> c")],
                         ["a <transcript> b", "plain", "a <transcript>b</transcript> c"])
        self.assertEqual((p.unwrap_tag('<answer id="1">x</answer>'), p.unwrap_tag("<answers>x</answers>")), ("x", None))

    def test_json(self):
        self.assertEqual(p.parse_json('```json\n{"a": 1}\n```'), {"a": 1})
        self.assertEqual(p.to_json({"ü": [1]}, indent=0), '{"ü": [1]}')
        self.refuses("Line 1", p.parse_json, "{")
        self.refuses("cannot be written", p.to_json, object())
        self.assertEqual((p.to_text("a"), p.to_text(3.0), p.to_text(1.5)), ("a", "3", "1.5"))


class Numbers(InFolder):
    def test_numbers(self):
        self.assertEqual((p.to_number(" 3.5 "), p.to_number("three"), p.to_number("nan")), (3.5, None, None))
        self.assertEqual([p.calculate(7, operation=how, other=2) for how in p.Operation], [9, 5, 14, 3.5, 1])
        self.assertEqual(p.calculate(7, operation=p.Operation.MULTIPLY, other=0), 0)
        self.refuses("divided by 0", p.calculate, 1, operation=p.Operation.DIVIDE, other=0)
        self.assertEqual(p.round_number(1.236), 1.24)
        self.assertEqual([p.to_whole(2.5, rounding=how) for how in p.Rounding], [3, 3, 2])
        self.assertEqual((p.smallest(2, 1), p.largest(2, 1), p.total([1, 2.5])), (1, 2, 3.5))


class Logic(InFolder):
    def test_compare(self):
        T = p.Compare
        for test, other, expected in ((T.EQUALS, "hello", True), (T.DIFFERS, "hello", False), (T.CONTAINS, "ELL", True), (T.LACKS, "x", True),
                                      (T.STARTS, "he", True), (T.ENDS, "he", False), (T.EMPTY, "", False), (T.MATCHES, "^h.*o$", True)):
            self.assertIs(p.compare_text("Hello", test=test, other=other), expected, test)
        self.assertIs(p.compare_text("Hello", test=T.EQUALS, other="hello", ignore_case=False), False)
        self.assertEqual([p.compare_numbers(2, test=test, other=2) for test in p.Size], [True, False, False, True, False, True])
        self.assertTrue(p.same([1], [1]))

    def test_yes_and_no(self):
        self.assertEqual((p.opposite(True), p.all_of(True, False), p.any_of(True, False)), (False, False, True))
        self.assertEqual((p.when("a", True), p.when("a", False), p.choose(False, 1, 2)), ("a", None, 2))
        self.assertEqual((p.route("a", True), p.route("a", False)), ({"yes": "a", "no": None}, {"yes": None, "no": "a"}))
        self.assertEqual((p.or_else(None, "b"), p.or_else("", "b"), p.first_present(None, 0), p.first_present(None)), ("b", "", 0, None))
        self.assertEqual((p.is_present(None), p.is_present("")), (False, True))
        self.assertEqual(p.require("a", True), "a")
        self.refuses("Too short", p.require, "a", False, message="Too short.")
        self.refuses("Enough", p.stop, "Enough.")


class Collections(InFolder):
    def test_lists(self):
        items = [3, 1, 3, 2]
        self.assertEqual((p.append(items, 4), p.make_list(1, 2), p.extend([1], [2], [3])), ([3, 1, 3, 2, 4], [1, 2], [1, 2, 3]))
        self.assertEqual((p.flatten([[1], [2, 3]]), p.first(items), p.first([]), p.last(items), p.last([])), ([1, 2, 3], 3, None, 2, None))
        self.assertEqual([p.item_at(items, position=at) for at in (2, -1, 9, -9)], [1, 2, None, None])
        self.refuses("start at 1", p.item_at, items, position=0)
        end = p.Side.END
        self.assertEqual((p.take(items, count=2), p.take(items, count=2, side=end), p.take(items, count=0, side=end)), ([3, 1], [3, 2], []))
        self.assertEqual((p.skip(items), p.skip(items, side=end), p.skip(items, count=9, side=end)), ([1, 3, 2], [3, 1, 3], []))
        self.assertEqual((p.count_items(items), p.reverse(items), p.unique(items)), (4, [2, 3, 1, 3], [3, 1, 2]))
        self.assertEqual((p.sort(items), p.sort([{"n": 2}, {"n": 1}], field="n")), ([1, 2, 3, 3], [{"n": 1}, {"n": 2}]))
        self.refuses("in order", p.sort, [1, "a"])
        self.refuses("Not every item", p.sort, [{"n": 1}, {}], field="n")
        self.assertEqual((p.has_item(items, 1), p.repeat("a", times=2), p.count_up(end=3), p.count_up(start=3, end=1, step=-1)),
                         (True, ["a", "a"], [1, 2, 3], [3, 2, 1]))
        self.refuses("step", p.count_up, step=0)
        self.assertEqual(items, [3, 1, 3, 2])

    def test_filter_and_field_of_each(self):
        made = p.filter_items(TURNS, field="role", test=p.Compare.EQUALS, other="user")
        self.assertEqual((p.pluck(made["kept"]), p.pluck(made["rest"])), (["hi", "bye"], ["hello"]))
        self.assertEqual(p.filter_items(["ab", "c"], other="b"), {"kept": ["ab"], "rest": ["c"]})

    def test_dictionaries(self):
        one = {"a": 1}
        self.assertEqual(p.make_dictionary(1, 2, names="x, y"), {"x": 1, "y": 2})
        self.refuses("Give 2 different names", p.make_dictionary, 1, 2, names="x")
        self.assertEqual((p.get_field(one, field="a"), p.set_field(one, 2, field="b"), p.remove_field(one, field="a")),
                         (1, {"a": 1, "b": 2}, {}))
        self.refuses("no field 'z'", p.get_field, one, field="z")
        self.assertEqual((p.has_field(one, field="a"), p.merge(one, {"a": 2}), p.keys(one), p.values(one)), (True, {"a": 2}, ["a"], [1]))
        deep = {"answers": [{"text": "x"}]}
        self.assertEqual((p.get_path(deep), p.get_path(deep, path="answers.2.text"), p.get_path(deep, path="a.b")), ("x", None, None))
        self.assertEqual(one, {"a": 1})

    def test_conversation(self):
        self.assertEqual(p.append_user([], "a"), p.new_conversation("a"))
        self.assertEqual(p.new_conversation(), [])
        self.assertEqual(p.append_assistant([], "a"), [p.new_turn("a", role=p.Role.ASSISTANT)])
        self.assertEqual(p.append_turn([], "a", role=p.Role.ASSISTANT), p.append_assistant([], "a"))
        self.assertEqual(p.turn_text(p.last_turn(TURNS, role=p.Role.ASSISTANT)), "hello")
        self.assertEqual((p.last_turn(TURNS), p.last_turn([])), (TURNS[2], None))
        self.refuses("not a turn", p.turn_text, {})
        self.assertEqual((p.keep_turns(TURNS, count=2), p.keep_turns(TURNS, count=2, start_with_user=False)), (TURNS[2:], TURNS[1:]))
        self.assertEqual(p.keep_turns(TURNS, count=0), [])
        self.assertEqual(p.conversation_text(TURNS[:2]), "User: hi\n\nAssistant: hello")


class Outside(InFolder):
    def test_files(self):
        self.assertEqual(p.load_json(), [])
        p.save_json(TURNS)
        self.assertEqual((p.load_json(), p.file_exists(), p.file_exists(file="no")), (TURNS, True, False))
        self.assertEqual(p.load_file(file="no.md", missing=""), "")
        with self.assertRaises(FileNotFoundError):
            p.load_file(file="no.md")
        p.save_file("one\n", file="notes/a.txt")
        p.append_line("two", file="notes/a.txt")
        self.assertEqual(p.list_folder(folder="notes", pattern="*.txt"), ["notes/a.txt"])
        self.assertEqual(p.load_file(file=p.list_folder(folder="notes")[0]), "one\ntwo\n")
        self.refuses("no folder", p.list_folder, folder="nowhere")
        self.refuses("file name", p.load_file, file=" ")
        (self.folder / "raw").write_bytes(b"\xff")
        self.refuses("not a text file", p.load_file, file="raw")

    def test_time(self):
        self.assertEqual(p.now(pattern="%Y"), str(datetime.now().year))
        self.assertTrue(all(p.now(show=show) for show in p.Moment))
        self.assertEqual(asyncio.run(p.wait("a", seconds=0)), "a")

    def test_desktop_nodes_only_reach_stand_ins(self):
        p.paste("a", method=p.Method.TYPE)
        self.assertEqual([(item.text, item.method) for item in self.host.pastes], [("a", "type")])
        with mock.patch("gruve.deliver.desktop.copy_clipboard") as copy:
            p.copy("b")
            copy.assert_called_once_with("b")
            copy.side_effect = RuntimeError("no clipboard helper found")
            self.refuses("not copied: no clipboard", p.copy, "b")
        with mock.patch.object(p._process, "run", mock.AsyncMock(return_value="")) as run:
            asyncio.run(p.notify("--text", title="Done"))
        self.assertEqual(run.await_args.args[0][-3:], ["--", "Done", "--text"])

    def test_run_program(self):
        run = lambda code, text="", **more: asyncio.run(p.run_program(text, command=f"'{sys.executable}' -c '{code}'", **more))
        self.assertEqual(run("print(input().upper())", "a"), "A")
        self.refuses("exited 3", run, "exit(3)")
        self.refuses("timed out", run, "import time; time.sleep(9)", seconds=.3)
        self.refuses("no program no-such", p.run_program, command="no-such-program")
        self.refuses("quote", p.run_program, command="'")
        self.refuses("name of a program", p.run_program, command="")

    def test_python(self):
        self.assertEqual(p.python(2, [3], code="[a + x for x in b]"), [5])
        self.refuses("ZeroDivisionError", p.python, code="1 / 0")


class Graphs(InFolder):
    def run_graph(self, function, *given):
        return asyncio.run(start(function, dict(zip((item.name for item in function.graph.params), given))))

    def test_when_or_else_and_route_choose_what_runs(self):
        @node
        def flow(text: str):
            loud = p.compare_text(text, test=p.Compare.ENDS, other="!")
            ways = p.route(text, loud)
            joined = p.first_present(p.change_case(ways.yes, to=p.Case.UPPER), p.strip(ways.no))
            allowed = p.when(text, loud)
            p.paste(allowed)
            return outputs(joined=joined, sure=p.or_else(allowed, p.text(value="calm")), there=p.is_present(allowed))
        self.assertEqual(self.run_graph(flow, " hey!"), {"joined": " HEY!", "sure": " hey!", "there": True})
        self.assertEqual(self.run_graph(flow, " hey"), {"joined": "hey", "sure": "calm", "there": False})
        self.assertEqual([item.text for item in self.host.pastes], [" hey!"])

    def test_fallback_and_fastest_pass_over_a_failure(self):
        @node
        def flow(text: str):
            bad = breaks(text)
            return outputs(fallback=p.fallback(bad, p.strip(text)), fastest=p.fastest(bad, slowly(text), p.strip(text)),
                           limited=p.fallback(p.time_limit(slowly(text), seconds=.05), text))
        self.assertEqual(self.run_graph(flow, "a "), {"fallback": "a", "fastest": "a", "limited": "a "})

    def test_a_node_that_was_stopped_or_failed_pastes_nothing(self):
        for end in (lambda text: p.wait(text, seconds=5), lambda text: p.python(text, code="a / 0")):
            @node
            def attempt(text: str) -> {"answer": str}:
                p.paste(text)
                return outputs(answer=end(text))

            @node
            def process(transcript: str) -> None:
                p.paste(transcript)
                p.paste(p.fallback(p.time_limit(attempt(transcript), seconds=.05), transcript))

            asyncio.run(start(process, {"transcript": "ABC"}))
            self.assertEqual([item.text for item in self.host.pastes], ["ABC", "ABC"])  # Its own, and what stood in.
            self.host.pastes.clear()

    def test_the_failure_is_told_when_nothing_worked(self):
        for choose in (p.fallback, p.fastest):
            @node
            def flow(text: str):
                return choose(breaks(text), breaks(text))
            self.refuses("It broke", self.run_graph, flow, "a")

    def test_fallback_prefers_the_upper_input_and_fastest_the_quick_one(self):
        async def after(seconds, value):
            await asyncio.sleep(seconds)
            return value

        async def both():
            return (await p.fallback(after(.03, "slow"), after(0, "quick")), await p.fastest(after(.03, "slow"), after(0, "quick")),
                    await p.fastest(after(0, ""), after(.01, "full")), await p.fallback(after(0, None)))
        self.assertEqual(asyncio.run(both()), ("slow", "quick", "full", None))


class Models(InFolder):
    def test_request_and_ask(self):
        there = p.endpoint(model="claude-opus-5-6")
        with StandIn(answer=lambda sent: sent.text.upper()) as provider:
            self.assertEqual(asyncio.run(p.request(there, TURNS)), {"role": "assistant", "content": "BYE"})
            self.assertEqual(asyncio.run(p.ask(there, "hi", "Shout.")), "HI")
        self.assertEqual([sent.system for sent in provider.requests], [None, "Shout."])
        self.assertEqual(provider.requests[0].turns, [(turn["role"], turn["content"]) for turn in TURNS])

    def test_ask_in_a_graph_with_a_model_that_refuses(self):
        @node
        def flow(text: str):
            bad = p.ask(p.endpoint(model="claude-opus-5-6"), text)
            good = p.ask(p.endpoint(model="claude-haiku-5-5"), text)
            return p.fallback(bad, good)
        with StandIn(answer=lambda sent: "fine" if "haiku" in sent.model else (400, "No.")):
            self.assertEqual(asyncio.run(start(flow, {"text": "a"})), {"result": "fine"})

    def test_judge_and_classify(self):
        with StandIn(score=lambda sent, name, question: .8 if "somebody" in question or "loud" in question else .2):
            self.assertEqual(asyncio.run(p.judge("a", question="Is it loud?")), {"answer": True, "probability": .8})
            self.assertFalse(asyncio.run(p.judge("a", provider=p.Judge.OPENROUTER, model="typesafe/jev-1.16"))["answer"])
            self.assertEqual(asyncio.run(p.classify("a")), {"name": "message", "probability": .8})
            self.assertEqual(asyncio.run(p.classify("a", at_least=.9)), {"name": None, "probability": .8})
        self.refuses("Write a question", p.judge, "a", question=" ")


if __name__ == "__main__":
    unittest.main()
