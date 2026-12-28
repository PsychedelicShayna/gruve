"""What runs at the same time, what waits, what is stopped, and graphs inside of graphs."""
import unittest

from gruve.nodes.testing import FolderCase


class Time(FolderCase):
    def test_independent_nodes_work_at_the_same_time(self):
        run = self.run_graph("a = slow(heard, 0.3)\nb = slow(heard, 0.3)\nreturn paste(join(a, b))")
        self.assertLess(run.done["ms"], 550)

    def test_the_first_answer_ends_the_race_and_the_others(self):
        run = self.run_graph("a = slow(heard)\nb = slow(heard, 0.05)\nreturn paste(first(a, b))")
        self.assertEqual((run.pasted, run.state("a"), run.why("a")), ("hello after 0.05", "cancelled", "`b` was first"))
        self.assertLess(run.done["ms"], 1000)

    def test_a_loser_that_somebody_else_needs_goes_on(self):
        run = self.run_graph("a = slow(heard, 0.3)\npaste(first(a, heard))\npaste(a)")
        self.assertEqual(run.pasted, "hello\nhello after 0.3")

    def test_a_loser_that_a_fallback_may_still_need_is_not_asked_twice(self):
        run = self.run_graph("a = count(heard)\nb = first(a, heard)\nc = nothing(b) or a\npaste(c)", """
def count(text):
    append("called", "count.md")
    time.sleep(0.2)
    return text + " counted"
""", real=True)
        self.assertEqual(run.pasted, "hello counted")
        self.assertEqual((self.home / "count.md").read_text(), "called\n")

    def test_a_cancelled_node_performs_no_more_effects(self):
        run = self.run_graph("return paste(first(late(heard), slow(heard, 0.02)) and wait(heard))", """
def late(text):
    time.sleep(0.1)
    append(text, "late.md")
    return text

def wait(text):
    time.sleep(0.3)
    return text
""", real=True)
        self.assertEqual(run.pasted, "hello")
        self.assertFalse((self.home / "late.md").exists())

    def test_within_counts_from_when_the_value_starts_being_made(self):
        run = self.run_graph("a = slow(heard, 0.4)\nb = slow(a, 0.05)\nc = within(b, seconds=0.3)\n"
                      "d = within(slow(heard), seconds=0.1) or heard\npaste(c)\npaste(d)")
        self.assertEqual(run.pasted, "hello after 0.4 after 0.05\nhello")
        self.assertEqual(run.why("slow"), "took longer than 0.1 s")

    def test_the_right_side_of_or_starts_only_if_it_is_needed(self):
        run = self.run_graph("a = shout(heard) or fail(heard)\nb = nothing(heard) or '' or shout(heard)\n"
                             "paste(a)\npaste(b)")
        self.assertEqual((run.pasted, run.state("fail")), ("HELLO!\nHELLO!", "idle"))

    def test_a_run_can_have_a_limit(self):
        run = self.run_graph("paste(heard)\nreturn slow(heard)", seconds=0.3)
        self.assertEqual((run.done["state"], run.done["why"], run.pasted), ("failed", "stopped after 0.3 s", "hello"))


class Inside(FolderCase):
    def test_a_graph_is_a_node_of_another_graph(self):
        run = self.run_graph("a = inner(heard)\nreturn paste(a)", "@graph\ndef inner(text, times=3):\n"
                      "    loud = shout(text, times=times)\n    append(loud, 'log.md')\n    return loud\n")
        self.assertEqual((run.pasted, run.value("a/loud")), ("HELLO!!!", "HELLO!!!"))
        self.assertEqual([effect["node"] for effect in run.effects], ["a/append", "paste"])

    def test_a_graph_without_an_end_is_stopped(self):
        run = self.run_graph("return paste(process(heard))")
        self.assertIn("calls itself without end", run.done["why"])

    def test_each_works_on_every_item_at_once_and_keeps_the_order(self):
        run = self.run_graph("parts = str.split(heard)\nloud = each(work, parts)\nreturn paste(loud)",
                      "def work(text):\n    time.sleep(0.2)\n    return None if text == 'b' else shout(text)\n",
                      words="a b c d")
        self.assertEqual(run.pasted, "A!\nC!\nD!")
        self.assertLess(run.done["ms"], 600)

    def test_each_fails_with_the_item_that_failed(self):
        run = self.run_graph("loud = each(fail, str.split(heard))\nreturn paste(loud)", words="a b")
        self.assertEqual((run.done["state"], run.done["line"]), ("failed", self.line_of("raise ValueError")))

    def test_a_plain_function_is_a_post_processor_too(self):
        self.write("plain.py", "from gruve.nodes import *\n\ndef process(heard):\n    print('one')\n"
                               "    if heard:\n        paste(heard.upper())\n        paste('more')\n")
        run = self.run_file("plain.py")
        self.assertEqual((run.pasted, run.printed, run.why("process")), ("HELLO\nmore", ["one"], "returned nothing"))


if __name__ == "__main__":
    unittest.main()
