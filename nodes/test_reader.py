import unittest

from gruve.nodes import reader

HEAD = "from gruve.nodes import *\n@graph\ndef process(heard):\n"


def read_body(*lines):
    """The graph of a `process` with these lines, or why it cannot be drawn."""
    return reader.read(HEAD + "".join(f"    {line}\n" for line in lines)).graphs["process"]


def describe(graph, id):
    """A node as (kind, title, [what each input gets])."""
    node = graph.nodes[id]
    inputs = [(argument.key, graph.find_wire(argument.node, argument.slot) or argument.node if argument.node
               else f"={argument.text}") for argument in node.arguments]
    return node.kind, node.title, inputs


class Graphs(unittest.TestCase):
    def test_a_line_that_binds_a_call_is_one_node(self):
        graph = read_body("loud = shout(heard, times=2)", "return paste(loud)")
        self.assertEqual(describe(graph, "loud"), ("call", "shout", [(0, "heard"), ("times", "=2")]))
        self.assertEqual(describe(graph, "paste"), ("call", "paste", [(0, "loud")]))
        self.assertEqual(graph.sinks, ["return"])

    def test_nested_calls_are_nodes_without_a_name_of_their_own(self):
        graph = read_body("best = first(ask(heard, 'a'), ask(heard, 'b'))")
        self.assertEqual(describe(graph, "best")[2], [(0, "ask"), (1, "ask#2")])
        self.assertEqual(describe(graph, "ask#2")[2], [(0, "heard"), (1, "='b'")])

    def test_a_tuple_gives_each_name_one_part(self):
        graph = read_body("urgent, rest = triage(heard)", "paste(urgent)", "copy(rest)")
        self.assertEqual(graph.nodes["paste"].arguments[0][2:4], ("urgent", 0))
        self.assertEqual(graph.nodes["copy"].arguments[0][2:4], ("urgent", 1))

    def test_the_same_name_again_is_a_new_wire(self):
        graph = read_body("text = tidy(heard)", "text = text.strip()", "return paste(text)")
        self.assertEqual(describe(graph, "text#2"), ("expression", "text.strip()", [("text", "text")]))
        self.assertEqual(graph.nodes["paste"].arguments[0].node, "text#2")

    def test_an_expression_is_titled_by_its_own_text_and_lists_each_wire_once(self):
        graph = read_body('both = f"{heard}, {tidy(heard)}, {heard}"')
        node = graph.nodes["both"]
        self.assertEqual((node.kind, node.title), ("expression", 'f"{heard}, {tidy(heard)}, {heard}"'))
        self.assertEqual([(argument.key, len(argument.spans)) for argument in node.arguments],
                         [("heard", 2), ("_2", 1)])

    def test_or_and_a_list_of_wires_are_nodes(self):
        graph = read_body("text = polish(heard) or heard", 'both = "-".join([text, heard, "x"])')
        self.assertEqual(describe(graph, "text"), ("or", "or", [(0, "polish"), (1, "heard")]))
        self.assertEqual(describe(graph, '[text, heard, "x"]')[2], [(0, "text"), (1, "heard"), (2, '="x"')])
        self.assertEqual(describe(graph, "both"), ("call", '"-".join', [(0, '[text, heard, "x"]')]))

    def test_what_python_may_skip_stays_inside_of_its_expression(self):
        graph = read_body("text = shout(heard) if heard else heard.strip()")
        self.assertEqual(list(graph.nodes), ["heard", "text"])

    def test_what_nobody_takes_is_a_sink_and_an_input_is_not(self):
        graph = read_body("log(heard)", "spare = tidy(heard)", "now = clock()")
        self.assertEqual(graph.sinks, ["log", "spare", "now"])

    def test_places_count_characters_and_not_bytes(self):
        text = HEAD + '    a = tidy("ü😀", heard)  # ä\n    return paste(a)\n'
        graph = reader.read(text).graphs["process"]
        spans = [text[slice(*argument.spans[0])] for argument in graph.nodes["a"].arguments]
        self.assertEqual(spans, ['"ü😀"', "heard"])

    def test_windows_line_ends_keep_every_place(self):
        text = (HEAD + "    a = tidy(heard)\n    return paste(a)\n").replace("\n", "\r\n")
        graph = reader.read(text).graphs["process"]
        self.assertEqual(text[slice(*graph.nodes["paste"].span)], "paste(a)")

    def test_a_call_that_is_returned_is_a_node_even_without_a_wire(self):
        self.assertEqual(list(read_body("return paste()").nodes), ["heard", "paste", "return"])
        self.assertEqual(list(read_body("paste(tidy())").nodes), ["heard", "paste"])

    def test_a_docstring_and_pass_are_no_nodes(self):
        self.assertEqual(list(read_body('"""Words."""', "pass").nodes), ["heard"])


class Names(unittest.TestCase):
    LINES = "a = tidy(lost, LIMIT, limit=os.sep)", "b = [one for one in a if one in SMALL]", "return paste(b or gone)"
    TOP = "import os\nLIMIT: int = 3\nfor SMALL in (1, 2): pass\ndef tidy(*words, limit): pass\n"

    def read(self, before):
        body = "".join(f"    {line}\n" for line in self.LINES)
        return reader.read(f"{before}{HEAD}{body}").graphs["process"]

    def test_names_without_any_meaning_are_found_and_the_rest_is_drawn(self):
        graph = self.read(self.TOP)
        self.assertEqual(graph.missing, (("lost", 8), ("gone", 10)))
        self.assertEqual(describe(graph, "or")[2], [(0, "b"), (1, "=gone")])

    def test_nobody_can_tell_what_comes_with_a_star(self):
        self.assertEqual(self.read("from words import *\n").missing, ())
        self.assertEqual(self.read("globals().update(lost=1, gone=2)\n").missing, ())


class Refusals(unittest.TestCase):
    def check(self, line, why, *lines):
        problem = read_body(*lines)
        self.assertIsInstance(problem, reader.Refused, problem)
        self.assertEqual(problem.line, line + 3)
        self.assertIn(why, problem.why)

    def test_control_flow_is_not_wiring(self):
        self.check(2, "`if` is not wiring", "a = tidy(heard)", "if a:", "    paste(a)")
        self.check(1, "`for` is not wiring", "for a in heard: paste(a)")
        self.check(1, "`with` is not wiring", "with heard: pass")

    def test_definitions_and_imports_belong_outside(self):
        self.check(1, "move `inner` out", "def inner(): pass")
        self.check(1, "top of the file", "import re")

    def test_each_line_binds_plain_names_once(self):
        self.check(1, "one name at a time", "a = b = heard")
        self.check(1, "`a = a …`", "a += heard")
        self.check(1, "`*b`", "a, *b = heard")
        self.check(1, "`a.b`", "a.b = heard")
        self.check(1, "line of its own", "a = tidy(b := heard)")

    def test_a_wire_has_to_be_made_before_it_is_used(self):
        self.check(1, "`b` is used before it is made", "a = tidy(b)", "b = tidy(heard)")
        self.check(1, "a function and a wire", "tidy = tidy(heard)")

    def test_waiting_belongs_to_the_graph(self):
        self.check(1, "without `await`", "a = await tidy(heard)")
        self.check(1, "cannot wait inside", "a = first(heard) if heard else heard")

    def test_nothing_follows_the_return(self):
        self.check(2, "nothing after", "return heard", "paste(heard)")

    def test_a_syntax_error_names_its_line(self):
        with self.assertRaises(reader.Refused) as problem:
            reader.read("a = 1\nb = (\n")
        self.assertEqual(problem.exception.line, 2)

    def test_the_other_graphs_of_a_file_stay_readable(self):
        module = reader.read(HEAD + "    if heard: pass\n\n@graph\ndef other(text):\n    return paste(text)\n")
        self.assertIsInstance(module.graphs["process"], reader.Refused)
        self.assertEqual(module.graphs["other"].sinks, ["return"])


class Files(unittest.TestCase):
    TEXT = '''"""About."""
from gruve.nodes import *
import re as regex
from shared.text import tidy as clean

@effect
def send(text, to="me", *more, loud: bool = False, **others):
    """Send it."""

class Voice:
    def __init__(self, name, /, pitch=1): pass

@graph
def process(heard): return paste(heard)
'''

    def test_functions_come_with_their_kind_parameters_and_text(self):
        module = reader.read(self.TEXT)
        self.assertEqual({name: one.kind for name, one in module.functions.items()},
                         {"send": "effect", "Voice": "class", "process": "graph"})
        send = module.functions["send"]
        self.assertEqual([one[:3] for one in send.parameters], [
            ("text", "plain", None), ("to", "plain", '"me"'), ("more", "rest", None), ("loud", "named", "False"),
            ("others", "others", None)])
        self.assertEqual((send.doc, send.line), ("Send it.", 7))
        self.assertTrue(self.TEXT[send.start:send.end].startswith("@effect\ndef send"))
        self.assertEqual([one.name for one in module.functions["Voice"].parameters], ["name", "pitch"])

    def test_a_function_that_always_returns_a_tuple_names_its_parts(self):
        module = reader.read("def a(x):\n    if x:\n        return urgent, None\n    return urgent, rest\n"
                             "def b(x):\n    if x: return None\n    return x, None\n"
                             "def c(x):\n    if x: return x\n    return x, x\n"
                             "def d(x):\n    def inner(): return 1\n    return x, x\n"
                             "def e(x):\n    return (x, None) if y else (None, x)\n")
        self.assertEqual({name: one.outputs for name, one in module.functions.items()},
                         {"a": ("urgent", "rest"), "b": ("x", "b_2"), "c": (), "d": ("d_1", "d_2"),
                          "e": ("e_1", "e_2")})

    def test_imports_say_where_a_name_comes_from(self):
        module = reader.read(self.TEXT)
        self.assertTrue(module.has_library)
        self.assertEqual(module.imports["clean"][:2], ("shared.text", "tidy"))
        self.assertEqual(module.imports["regex"][:2], ("re", None))
        self.assertEqual(self.TEXT[slice(*module.last_import)], "from shared.text import tidy as clean")


if __name__ == "__main__":
    unittest.main()
