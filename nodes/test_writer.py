"""What each edit on the canvas does to the text of a file."""
from pathlib import Path
import unittest

from gruve.nodes import library, reader, writer
from gruve.nodes.writer import CannotEdit, Sketch, read_pins

HEAD = '''"""Notes."""
from gruve.nodes import *


def tidy(text):
    return text.strip()  # ü


def shout(text, times=1):
    return text


def join(*parts, by=", "):
    return by.join(parts)


def add(one, two, three=""):
    return one + two


def triage(text):
    return urgent, rest


'''
LIBRARY = reader.read(Path(library.__file__).read_text(encoding="utf-8"))


def find(module, title):
    return module.functions.get(title) or LIBRARY.functions.get(title)


class SketchCase(unittest.TestCase):
    def sketch(self, *lines, text=None):
        body = "".join(f"    {line}\n" if line else "\n" for line in lines)
        return Sketch(text or HEAD + "@graph\ndef process(heard):\n" + body, "process", find)

    def check(self, sketch, *lines, head=HEAD):
        """The body now has these lines, and the rest of the file is as it was."""
        self.assertEqual(sketch.text, head + "@graph\ndef process(heard):\n" + "".join(
            f"    {line}\n" if line else "\n" for line in lines))

    def refuse(self, why, edit, *arguments, **named):
        with self.assertRaises(CannotEdit) as refusal:
            edit(*arguments, **named)
        self.assertIn(why, str(refusal.exception))


class Connect(SketchCase):
    def test_a_wire_replaces_what_was_there(self):
        sketch = self.sketch("a = tidy(heard)", "b = shout(a, times=2)  # loud", "return paste(b)")
        sketch.connect("heard", None, "b", "text")
        self.check(sketch, "a = tidy(heard)", "b = shout(heard, times=2)  # loud", "return paste(b)")
        self.assertEqual(sketch.selected, "b")

    def test_an_open_input_gets_the_next_place_or_its_keyword(self):
        sketch = self.sketch("a = add()", "b = add(heard)", "c = shout(heard)", "d = add(three=heard)")
        sketch.connect("heard", None, "a", "two")
        sketch.connect("heard", None, "b", "two")
        sketch.connect("heard", None, "c", "times")
        sketch.connect("heard", None, "d", "one")
        self.check(sketch, "a = add(two=heard)", "b = add(heard, heard)", "c = shout(heard, times=heard)",
                   "d = add(heard, three=heard)")

    def test_a_function_of_any_number_gets_one_more(self):
        sketch = self.sketch('a = join(by="-")', "b = join(heard, by=heard)", "c = first(heard)")
        for node, port in ("a", "parts"), ("b", "parts"), ("c", "values"):
            sketch.connect("heard", None, node, port)
        self.check(sketch, 'a = join(heard, by="-")', "b = join(heard, heard, by=heard)", "c = first(heard, heard)")

    def test_or_and_lists_and_the_return_take_more(self):
        sketch = self.sketch("a = tidy(heard) or heard", 'b = paste([heard, "x"])', "return a")
        sketch.connect("heard", None, "a", "or")
        sketch.connect("a", None, '[heard, "x"]', "+")
        sketch.connect("b", None, "return", "+")
        self.check(sketch, "a = tidy(heard) or heard or heard", 'b = paste([heard, "x", a])', "return a, b")

    def test_a_second_wire_can_be_a_fallback_or_a_race(self):
        sketch = self.sketch("a = tidy(heard)", "b = shout(heard)", "paste(a)", "copy(tidy(a) if a else a)",
                             "notify(a)", "log(a)", "keep('x' if limit else 'y')")
        sketch.connect("b", None, "paste", "text", join="old or new")
        sketch.connect("b", None, "notify", "text", join="first")
        sketch.connect("b", None, "log", "1", join="new or old")
        sketch.connect("b", None, "keep", "1", join="new or old")
        self.refuse("circle", sketch.connect, "paste", None, "a", "text", join="new or old")
        self.check(sketch, "a = tidy(heard)", "b = shout(heard)", "paste(a or b)", "copy(tidy(a) if a else a)",
                   "notify(first(a, b))", "log(b or a)", "keep(b or ('x' if limit else 'y'))")
        self.refuse("Write the `or` in its line", sketch.connect, "b", None, "tidy(a) if a else a", "a",
                    join="new or old")
        sketch.connect("b", None, "tidy(a) if a else a", "a")
        self.assertIn("copy(tidy(b) if b else b)", sketch.text)

    def test_a_nested_node_gets_a_line_when_something_else_needs_it(self):
        sketch = self.sketch("b = shout()", "return paste(tidy(heard))")
        sketch.connect("tidy", None, "b", "text")
        self.check(sketch, "tidy_out = tidy(heard)", "b = shout(tidy_out)", "return paste(tidy_out)")

    def test_what_a_wire_replaces_keeps_its_node(self):
        sketch = self.sketch("a = shout(heard)", "return paste(tidy(heard))")
        sketch.connect("a", None, "paste", "text")
        self.check(sketch, "a = shout(heard)", "tidy_out = tidy(heard)", "return paste(a)")

    def test_a_part_of_a_tuple_is_a_wire_of_its_own(self):
        sketch = self.sketch("urgent, rest = triage(heard)", "a = shout()")
        sketch.connect("urgent", 1, "a", "text")
        self.check(sketch, "urgent, rest = triage(heard)", "a = shout(rest)")

    def test_lines_move_with_their_comments_when_the_order_has_to_change(self):
        sketch = self.sketch("# About a.", "a = shout(heard)  # a", "", "b = add(a, heard)", "c = tidy(heard)",
                             "# Last.", "return paste(b)")
        sketch.connect("c", None, "a", "text")
        self.check(sketch, "", "c = tidy(heard)", "# About a.", "a = shout(c)  # a", "b = add(a, heard)", "# Last.",
                   "return paste(b)")

    def test_a_circle_is_refused_and_changes_nothing(self):
        sketch = self.sketch("a = shout(heard)", "b = tidy(a)", "return paste(b)")
        before = sketch.text
        self.refuse("`b` already needs `a`, so this would go in a circle", sketch.connect, "b", None, "a", "text")
        self.refuse("circle", sketch.connect, "a", None, "a", "times")
        self.assertEqual(sketch.text, before)

    def test_a_name_that_was_bound_again_is_told_apart(self):
        sketch = self.sketch("text = tidy(heard)", "text = shout(text)", "a = shout()", "return paste(text)")
        sketch.connect("text", None, "a", "text")
        self.check(sketch, "text = tidy(heard)", "text_2 = shout(text)", "a = shout(text)", "return paste(text_2)")

    def test_an_input_that_does_not_exist_is_named(self):
        self.refuse("has no input `volume`", self.sketch("a = shout(heard)").connect, "heard", None, "a", "volume")


class Disconnect(SketchCase):
    def test_what_follows_keeps_its_meaning(self):
        sketch = self.sketch("a = add(heard, tidy(heard), heard)", "b = join(heard, a, heard)",
                             "c = shout(heard, times=a)")
        sketch.disconnect("a", "one")
        sketch.disconnect("b", "parts#2")
        sketch.disconnect("c", "times")
        self.check(sketch, "a = add(two=tidy(heard), three=heard)", "b = join(heard, heard)", "c = shout(heard)")

    def test_a_nested_node_stays_as_a_line(self):
        sketch = self.sketch("return paste(tidy(heard))")
        sketch.disconnect("paste", "text")
        self.check(sketch, "tidy_out = tidy(heard)", "return paste()")

    def test_a_nested_node_without_wires_does_not_turn_into_a_setting(self):
        sketch = self.sketch("a = shout(tidy(heard), times=2)")
        sketch.disconnect("tidy", "text")
        self.check(sketch, "tidy_out = tidy()", "a = shout(tidy_out, times=2)")

    def test_an_or_with_one_side_left_goes_away(self):
        sketch = self.sketch("a = tidy(heard)", "b = a or heard", "c = tidy(heard) or a", "paste(b)", "paste(c)")
        sketch.disconnect("b", "1")
        sketch.disconnect("c", "2")
        self.check(sketch, "a = tidy(heard)", "c = tidy(heard)", "paste(heard)", "paste(c)")

    def test_a_longer_or_only_loses_one(self):
        sketch = self.sketch("a = tidy(heard)", "b = a or heard or a")
        sketch.disconnect("b", "1")
        self.check(sketch, "a = tidy(heard)", "b = heard or a")
        sketch = self.sketch("a = tidy(heard)", "b = a or heard or a")
        sketch.disconnect("b", "3")
        self.check(sketch, "a = tidy(heard)", "b = a or heard")

    def test_the_return_goes_with_its_last_wire(self):
        sketch = self.sketch("a = tidy(heard)", "return a, heard")
        sketch.disconnect("return", "1")
        self.check(sketch, "a = tidy(heard)", "return heard")
        sketch.disconnect("return", "1")
        self.check(sketch, "a = tidy(heard)")

    def test_a_wire_inside_of_an_expression_belongs_to_its_text(self):
        self.refuse("Change that line instead", self.sketch('a = f"{heard}!"').disconnect, "a", "heard")

    def test_arguments_over_several_lines_keep_their_shape(self):
        sketch = self.sketch("a = add(", "    heard,  # one", "    tidy(heard),", "    heard,", ")")
        sketch.disconnect("a", "three")
        self.check(sketch, "a = add(", "    heard,  # one", "    tidy(heard),", ")")


class Nodes(SketchCase):
    def test_a_new_node_goes_before_the_return_and_is_named_after_its_function(self):
        sketch = self.sketch("a = tidy(heard)", "return paste(a)")
        sketch.add("shout()", function=sketch.module.functions["shout"])
        sketch.add("shout()", function=sketch.module.functions["shout"], source="a")
        self.check(sketch, "a = tidy(heard)", "shout_out = shout()", "shout_out_2 = shout(a)", "return paste(a)")
        self.assertEqual(sketch.selected, "shout_out_2")

    def test_a_function_that_returns_a_tuple_brings_a_wire_for_each_part(self):
        sketch = self.sketch("pass")
        sketch.add("triage()", function=sketch.module.functions["triage"], source="heard")
        self.check(sketch, "urgent, rest = triage(heard)")

    def test_an_effect_needs_no_name(self):
        sketch = self.sketch("a = tidy(heard)")
        sketch.add("copy()", function=LIBRARY.functions["copy"], source="a")
        self.check(sketch, "a = tidy(heard)", "copy(a)")
        self.assertEqual(sketch.selected, "copy")

    def test_the_library_knows_better_names(self):
        sketch = self.sketch("pass")
        sketch.add("ask()", function=LIBRARY.functions["ask"], source="heard")
        sketch.add("heard.upper()")
        self.check(sketch, "answer = ask(heard)", "upper_out = heard.upper()")

    def test_a_node_goes_into_a_wire(self):
        sketch = self.sketch("a = tidy(heard)", "b = shout(a, times=a)", "return paste(shout(b))")
        sketch.insert("b", "text", "join()", sketch.module.functions["join"])
        self.assertEqual(sketch.selected, "join_out")
        sketch.insert("paste", "text", "tidy()", sketch.module.functions["tidy"])
        self.check(sketch, "a = tidy(heard)", "join_out = join(a)", "b = shout(join_out, times=a)",
                   "shout_out = shout(b)", "tidy_out = tidy(shout_out)", "return paste(tidy_out)")

    def test_a_deleted_node_with_one_input_hands_that_on(self):
        sketch = self.sketch("a = tidy(heard)", "b = shout(a, times=2)", "c = add(b, f'{b}!')", "return paste(tidy(c))")
        sketch.delete("b")
        sketch.delete("tidy")
        self.check(sketch, "a = tidy(heard)", "c = add(a, f'{a}!')", "return paste(c)")

    def test_a_deleted_node_with_a_nested_input_leaves_that_in_its_place(self):
        sketch = self.sketch("a = shout(tidy(heard), times=2)", "return paste(a)")
        sketch.delete("a")
        self.check(sketch, "a = tidy(heard)", "return paste(a)")

    def test_a_deleted_node_with_several_inputs_leaves_open_ones(self):
        sketch = self.sketch("a = tidy(heard)", "b = add(a, tidy(heard))", "c = join(b, a)", "return paste(b)")
        sketch.delete("b")
        self.check(sketch, "a = tidy(heard)", "tidy_out = tidy(heard)", "c = join(a)", "return paste()")
        sketch = self.sketch("a = add(heard, tidy(heard))", "b = f'{a}!'")
        self.refuse("`a` is used in `f'{a}!'`", sketch.delete, "a")

    def test_a_deleted_effect_leaves_what_it_took(self):
        sketch = self.sketch("# Say it.", "notify(tidy(heard))", "return paste(heard)")
        sketch.delete("notify")
        self.check(sketch, "tidy_out = tidy(heard)", "# Say it.", "return paste(heard)")
        sketch.delete("return")
        self.check(sketch, "tidy_out = tidy(heard)", "# Say it.", "paste(heard)")
        sketch = self.sketch("return (heard if heard else 'x')")
        sketch.delete("return")
        self.check(sketch, "(heard if heard else 'x')")

    def test_the_last_line_leaves_pass(self):
        sketch = self.sketch("paste(heard)")
        sketch.delete("paste")
        self.check(sketch, "pass")
        self.refuse("input of the graph", sketch.delete, "heard")

    def test_a_wire_is_renamed_wherever_it_is_used(self):
        sketch = self.sketch("a, b = triage(heard)", "c = f'{b} {[x + b for x in a]}'",
                             "return paste(b, times=tidy(b))")
        sketch.rename("a", 1, "later")
        sketch.rename("heard", None, "words")
        self.assertEqual(sketch.text, HEAD + "@graph\ndef process(words):\n    a, later = triage(words)\n"
                         "    c = f'{later} {[x + later for x in a]}'\n    return paste(later, times=tidy(later))\n")
        self.assertEqual(sketch.selected, "words")
        sketch.rename("tidy", None, "times")
        self.assertIn("    times = tidy(later)\n    return paste(later, times=times)", sketch.text)

    def test_a_name_that_means_something_else_is_refused(self):
        sketch = self.sketch("a = tidy(heard)")
        self.refuse("already is a wire", sketch.rename, "a", None, "heard")
        self.refuse("is a function of this file", sketch.rename, "a", None, "shout")
        self.refuse("cannot be a name", sketch.rename, "a", None, "my wire")
        self.refuse("cannot be a name", sketch.rename, "a", None, "class")

    def test_a_node_is_duplicated_with_its_settings(self):
        sketch = self.sketch("a = shout(heard, times=3)", "paste(a)")
        sketch.duplicate("a")
        sketch.duplicate("paste")
        self.check(sketch, "a = shout(heard, times=3)", "a_2 = shout(heard, times=3)", "paste(a)", "paste(a)")
        self.assertEqual(sketch.selected, "paste#2")

    def test_a_fallback_and_a_limit_are_written_around_the_call(self):
        sketch = self.sketch("answer = ask(heard, 'x')", "return paste(answer)", )
        sketch.limit("answer")
        sketch.fall_back("answer", "heard", None)
        self.check(sketch, "answer = within(ask(heard, 'x'), seconds=4) or heard", "return paste(answer)")
        self.assertEqual((sketch.selected, sketch.graph.nodes["answer"].kind), ("answer", "or"))
        sketch = self.sketch("a = heard if heard else 'x'", "b = tidy(heard)")
        sketch.fall_back("a", "b", None)
        self.check(sketch, "b = tidy(heard)", "a = (heard if heard else 'x') or b")

    def test_a_tuple_is_split_into_its_parts(self):
        sketch = self.sketch("both = triage(heard)", "paste(both)", "copy(triage(heard))")
        sketch.split("both", ["urgent", "rest"])
        sketch.split("triage", ["urgent", "rest"])
        self.check(sketch, "urgent, rest = triage(heard)", "paste(urgent)", "urgent_2, rest_2 = triage(heard)",
                   "copy(urgent_2)")

    def test_a_line_can_be_written_by_hand(self):
        sketch = self.sketch("a = tidy(heard)", "return paste(a)")
        sketch.rewrite("a", "a = shout(tidy(heard), times=2)")
        self.check(sketch, "a = shout(tidy(heard), times=2)", "return paste(a)")
        self.refuse("Line", sketch.rewrite, "a", "a = (")
        self.refuse("not wiring", sketch.rewrite, "a", "if heard: pass")
        sketch.rewrite("a", " ")
        self.check(sketch, "return paste(a)")

    def test_a_wire_that_gets_another_name_in_its_line_keeps_its_users(self):
        sketch = self.sketch("a, b = triage(heard)", "c = shout(a)", "return paste(a or b or c)")
        sketch.rewrite("a", "urgent, b = triage(heard)")
        self.check(sketch, "urgent, b = triage(heard)", "c = shout(urgent)", "return paste(urgent or b or c)")
        sketch.rewrite("urgent", "b, urgent = triage(heard)")  # Two parts changed places, and that is meant.
        self.check(sketch, "b, urgent = triage(heard)", "c = shout(urgent)", "return paste(urgent or b or c)")
        sketch.rewrite("c", "loud, rest = triage(urgent)")
        self.check(sketch, "b, urgent = triage(heard)", "loud, rest = triage(urgent)",
                   "return paste(urgent or b or loud)")
        sketch.rewrite("b", "b, loud = triage(heard)")  # This name would mean something else further down.
        self.check(sketch, "b, loud = triage(heard)", "loud, rest = triage(urgent)",
                   "return paste(urgent or b or loud)")

    def test_a_node_stays_where_it_was_put_when_its_line_is_written_by_hand(self):
        sketch = self.sketch("a = shout(tidy(heard))", "return paste(a)")
        sketch.pin({"a": (10, 20), "tidy": (30, 40)})
        sketch.rewrite("a", "louder = shout(text=tidy(heard))")
        self.assertEqual(read_pins(sketch.finish())["process"], {"louder": (10, 20), "tidy": (30, 40)})
        sketch.rewrite("louder", "louder = shout(heard)")
        self.assertEqual(read_pins(sketch.finish())["process"], {"louder": (10, 20)})


class Shapes(SketchCase):
    """Ways to write a body that are not one statement per line."""
    LINE = HEAD + "@graph\ndef process(heard): return paste(heard)\n"

    def test_a_body_on_the_line_of_the_def_gets_lines(self):
        sketch = self.sketch(text=self.LINE)
        sketch.add("tidy()", function=sketch.module.functions["tidy"], source="heard")
        self.check(sketch, "tidy_out = tidy(heard)", "return paste(heard)")

    def test_statements_that_share_a_line_get_their_own(self):
        sketch = self.sketch("a = tidy(heard); b = shout(a); return paste(b)")
        sketch.delete("a")
        self.check(sketch, "b = shout(heard)", "return paste(b)")

    def test_a_simple_change_leaves_such_a_body_alone(self):
        sketch = self.sketch("a = tidy(heard); return paste(a)")
        sketch.rename("a", None, "words")
        self.check(sketch, "words = tidy(heard); return paste(words)")

    def test_other_line_ends_and_a_missing_last_one_stay(self):
        text = (HEAD + "@graph\ndef process(heard):\n\ta = tidy(heard)\n\treturn paste(a)").replace("\n", "\r\n")
        sketch = self.sketch(text=text)
        sketch.add("shout()", function=sketch.module.functions["shout"], source="a")
        self.assertEqual(sketch.text, text.replace("\treturn", "\tshout_out = shout(a)\r\n\treturn"))
        sketch.delete("return")
        sketch.add("copy()", function=LIBRARY.functions["copy"], source="a")
        self.assertTrue(sketch.text.endswith("\tshout_out = shout(a)\r\n\tpaste(a)\r\n\tcopy(a)"), sketch.text[-80:])


class Files(SketchCase):
    def test_an_import_joins_the_line_of_the_same_file(self):
        sketch = self.sketch("pass")
        self.assertEqual(sketch.bring_in("shared.text", "clean"), "clean")
        self.assertEqual(sketch.bring_in("shared.text", "trim"), "trim")
        self.assertEqual(sketch.bring_in("shared.text", "clean"), "clean")
        self.assertEqual(sketch.bring_in("shared.other", "tidy"), "tidy_2")
        self.check(sketch, "pass", head=HEAD.replace("import *\n", "import *\nfrom shared.text import clean, trim\n"
                                                     "from shared.other import tidy as tidy_2\n"))

    def test_a_new_function_goes_above_the_graph(self):
        sketch = self.sketch("pass")
        sketch.add_function("soften")
        self.check(sketch, "pass", head=HEAD + "def soften(text):\n    return text\n\n\n")
        self.refuse("already taken", sketch.add_function, "tidy")
        self.refuse("already taken", sketch.add_function, "paste")

    def test_a_graph_can_be_added_to_any_file(self):
        self.assertEqual(writer.add_graph(""), writer.make_post_processor().replace("\n\n\n", "\n\n\n"))
        text = writer.add_graph('"""Text."""\nimport re\n\ndef tidy(text): return text\n', "polish")
        self.assertEqual(text, '"""Text."""\nimport re\nfrom gruve.nodes import graph\n\n'
                               "def tidy(text): return text\n\n\n@graph\ndef polish(text):\n    return text\n")
        self.assertEqual(reader.read(text).graphs["polish"].sinks, ["return"])

    def test_places_on_the_canvas_are_one_comment_per_graph_at_the_end(self):
        text = writer.make_post_processor()
        pinned = writer.write_pins(text, "process", {"heard": (10, -20), 'f"{a};{b}"': (1.4, 2)})
        self.assertEqual(pinned, text + '\n\n# canvas process: heard 10,-20; "f\\"{a};{b}\\"" 1,2\n')
        self.assertEqual(writer.read_pins(pinned), {"process": {"heard": (10, -20), 'f"{a};{b}"': (1, 2)}})
        both = writer.write_pins(pinned, "other", {"text": (0, 0)})
        self.assertEqual(writer.read_pins(both).keys(), {"process", "other"})
        self.assertEqual(writer.write_pins(writer.write_pins(both, "process", {}), "other", {}), text)
        grown = writer.add_graph(both, "last")
        self.assertTrue(grown.endswith("# canvas other: text 0,0\n"))

    def test_a_node_keeps_its_place_under_another_name(self):
        sketch = self.sketch("a = triage(heard)", "return paste(shout(a))")
        sketch.pin({"a": (5, 6), "shout": (7, 8), "paste": (9, 9)})
        sketch.rename("a", None, "b")
        self.assertEqual(writer.read_pins(sketch.finish()),
                         {"process": {"b": (5, 6), "shout": (7, 8), "paste": (9, 9)}})
        sketch = Sketch(sketch.finish(), "process", find)
        sketch.split("b", ("urgent", "rest"))
        sketch.fall_back("shout", "heard", None)
        sketch.delete("paste")
        self.assertEqual(writer.read_pins(sketch.finish()), {"process": {"urgent": (5, 6), "shout": (7, 8)}})

    def test_a_function_can_be_taken_out(self):
        for text, name, left in (
                ("import re\n\n\ndef a(x):\n    return x\n\n\ndef b(x):\n    return x\n", "a",
                 "import re\n\n\ndef b(x):\n    return x\n"),
                ("import re\n\n\n@graph\ndef b(x):\n    return x\n", "b", "import re\n"),
                ("def a(x): return x\n# about b\ndef b(x): return x", "a", "# about b\ndef b(x): return x"),
                ("def a(x): return x\n", "a", "")):
            with self.subTest(text):
                self.assertEqual(writer.remove_function(text, name), left)
        with self.assertRaisesRegex(CannotEdit, "no function `c`"):
            writer.remove_function("def a(x): return x\n", "c")


if __name__ == "__main__":
    unittest.main()
