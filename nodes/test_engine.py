"""What becomes of values, of nothing and of failures on their way through a graph."""
import os
import unittest
from unittest.mock import patch

from gruve.nodes.testing import FolderCase


class Values(FolderCase):
    # Values ------------------------------------------------------------------------------

    def test_words_go_through_the_graph_and_come_out_as_a_paste(self):
        run = self.run_graph("loud = shout(heard, times=2)\nreturn paste(loud)")
        self.assertEqual((run.done["state"], run.pasted), ("value", "HELLO!!"))
        self.assertEqual(run.value("loud"), "HELLO!!")
        self.assertTrue(run.effects[0]["held"])

    def test_a_tuple_sends_words_one_way_or_the_other(self):
        run = self.run_graph("a, b = split(heard)\nx = shout(a)\ny = shout(b)\npaste(x)\npaste(y)",
                      "def split(text): return (text, None)")
        self.assertEqual(run.nodes["a"]["parts"], {"a": "hello", "b": None})
        self.assertEqual((run.pasted, run.state("y")), ("HELLO!", "nothing"))
        self.assertEqual(run.why("y"), "did not run: `b` is nothing")

    def test_a_tuple_of_the_wrong_size_fails_and_says_so(self):
        run = self.run_graph("a, b = split(heard)\npaste(a)", "def split(text): return 1, 2, 3")
        self.assertIn("returned 3 values for 2 names: a, b", run.done["why"])
        self.assertEqual((run.done["file"], run.done["line"]), ("notes.py", self.line_of("a, b =")))

    def test_an_expression_is_a_node_like_any_other(self):
        run = self.run_graph('return paste(f"{heard.strip()}, {shout(heard)}")')
        self.assertEqual(run.pasted, "hello, HELLO!")

    def test_methods_and_functions_of_python_are_nodes(self):
        run = self.run_graph("import_free = str.title(heard)\nn = len(heard)\nreturn paste([import_free, n])")
        self.assertEqual(run.pasted, "Hello\n5")

    def test_async_functions_and_generators_give_what_they_make(self):
        run = self.run_graph("a = later(heard)\nb = pieces(heard)\nreturn paste([a, *b])", """
            import asyncio
            async def later(text):
                await asyncio.sleep(0.01)
                return text + " later"
            def pieces(text):
                yield from text[:2]
            """.replace("\n            ", "\n"))
        self.assertEqual(run.pasted, "hello later\nh\ne")

    # Values know where they come from -------------------------------------------------------

    def test_text_keeps_the_data_of_what_it_was_made_from(self):
        run = self.run_graph("a = mark(heard)\nb = shout(a)\nreturn paste(str(b.data))",
                      "def mark(text): return Value(text, language='en')")
        self.assertEqual(run.pasted, "{'language': 'en'}")

    def test_a_value_that_is_handed_on_keeps_its_origin(self):
        run = self.run_graph("a = slow(heard)\nb = shout(heard)\nc = first(a, b)\nd = c or heard\n"
                             "return paste(d.origin)")
        self.assertEqual(run.pasted, "b")

    # Nothing -----------------------------------------------------------------------------

    def test_an_input_with_a_default_is_optional(self):
        run = self.run_graph("a = nothing(heard)\nb = add(heard, a)\nreturn paste(b)",
                      "def add(text, note='no note', end='.'): return text + ', ' + note + end")
        self.assertEqual(run.pasted, "hello, no note.")

    def test_a_function_of_any_number_takes_what_came(self):
        run = self.run_graph("a = nothing(heard)\nb = join(a, heard, a)\nc = join(a, a)\npaste(b)\npaste(c)")
        self.assertEqual((run.pasted, run.why("c")), ("hello", "did not run: nothing came"))

    def test_a_list_holds_what_came(self):
        run = self.run_graph('a = nothing(heard)\nreturn paste("+".join([heard, a, heard]))')
        self.assertEqual(run.pasted, "hello+hello")

    def test_an_input_that_is_not_connected_is_nothing_with_a_reason(self):
        run = self.run_graph("a = shout()\npaste(a)\npaste(heard)")
        self.assertEqual((run.why("a"), run.pasted), ("`text` is not connected", "hello"))

    def test_without_a_paste_nothing_is_pasted(self):
        run = self.run_graph("return shout(heard)")
        self.assertEqual((run.done["state"], run.pasted, run.done["returned"]), ("nothing", None, "HELLO!"))

    # Failures ----------------------------------------------------------------------------

    def test_a_failure_that_reaches_a_paste_names_its_file_and_line(self):
        run = self.run_graph("a = fail(heard)\nb = shout(a)\nreturn paste(b)")
        self.assertEqual({key: run.done[key] for key in ("state", "why", "file", "line", "node")},
                         dict(state="failed", why="ValueError: no hello", file="notes.py",
                              line=self.line_of("raise ValueError"), node="a"))
        self.assertEqual(run.why("b"), "did not run: `a` failed")
        self.assertIsNone(run.pasted)

    def test_a_failure_in_one_branch_does_not_cost_the_words_of_another(self):
        run = self.run_graph("a = fail(heard)\nappend(a, 'log.md')\nreturn paste(heard)")
        self.assertEqual((run.done["state"], run.pasted), ("failed", "hello"))

    def test_or_and_within_and_first_absorb_a_failure(self):
        run = self.run_graph("a = fail(heard) or heard\nb = first(fail(heard), shout(heard))\n"
                      "c = within(fail(heard))\nreturn paste(join(a, b, c))")
        self.assertEqual((run.done["state"], run.pasted), ("value", "hello-HELLO!"))
        self.assertEqual(run.why("c"), "`fail#3` failed")

    def test_a_run_that_lost_all_words_to_a_failure_is_not_a_quiet_nothing(self):
        for body in "return paste(within(fail(heard)))", "a = within(fail(heard))\nb = shout(a)\npaste(b)":
            run = self.run_graph(body)
            self.assertEqual((run.done["state"], run.done["why"]), ("failed", "ValueError: no hello"))
        run = self.run_graph("a = fail(heard) or heard\nb = nothing(a)\npaste(b)")
        self.assertEqual(run.done["state"], "nothing")  # The failure was made up for, so it is not the reason.

    def test_a_graph_that_cannot_be_drawn_does_not_run(self):
        run = self.run_graph("if heard:\n    paste(heard)")
        self.assertEqual([run.done[key] for key in ("state", "file", "line")],
                         ["failed", "notes.py", self.line_of("if heard")])
        self.assertIn("`if` is not wiring", run.done["why"])

    # Effects -----------------------------------------------------------------------------

    def test_pastes_follow_the_order_of_the_graph_and_not_of_time(self):
        run = self.run_graph("paste(slow(heard, 0.1))\npaste('second')")
        self.assertEqual(run.pasted, "hello after 0.1\nsecond")

    def test_a_test_only_says_what_an_effect_would_do(self):
        body = "append(heard, 'log/a.md')\nreturn send(heard, to='me')"
        more = "@effect\ndef send(text, to): append(text, 'sent.md')\n"
        run = self.run_graph(body, more)
        self.assertCountEqual([(one["name"], one["value"], one["others"], one["held"]) for one in run.effects],
                              [("append", "hello", ["log/a.md"], True), ("send", "hello", ["me"], True)])
        self.assertEqual([path.name for path in self.home.iterdir()], ["notes.py"])
        self.run_graph(body, more, real=True)
        self.assertEqual((self.home / "log/a.md").read_text(), "hello\n")
        self.assertEqual((self.home / "sent.md").read_text(), "hello\n")


class Library(FolderCase):
    def test_a_notification_that_nobody_can_show_says_why(self):
        from gruve.nodes import library
        self.write("bin/notify-send", "#!/bin/sh\necho 'There is no such service.' >&2\nexit 1\n")
        (self.home / "bin/notify-send").chmod(0o755)
        with patch.dict(os.environ, PATH=f"{self.home / 'bin'}:{os.environ['PATH']}"):
            with self.assertRaisesRegex(RuntimeError, "nothing shows notifications here. There is no such service."):
                library.notify("hello")

    def test_the_models_are_those_of_gruve(self):
        from gruve.nodes import library
        from gruve.post import models
        for name in ("HAIKU", "LUNA", "JEV"):
            self.assertEqual(models.Model(*getattr(library, name)), getattr(models, name))
        self.assertEqual(models.Model(*library.Model("openai", "x")), models.Model("openai", "x"))

    def test_without_a_run_everything_is_ordinary_python(self):
        from gruve.nodes import first, paste, within
        self.assertEqual(paste("a"), "a")
        self.assertEqual(first(None, "", within("b")), "b")
        self.assertEqual(example("x"), "X")


from gruve.nodes import graph  # noqa: E402  The graph below is read from this very file.


@graph
def example(text):
    loud = text.upper()
    return loud


if __name__ == "__main__":
    unittest.main()
