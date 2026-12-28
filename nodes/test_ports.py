"""Which inputs a node has, and which of them it cannot do without."""
import unittest

from gruve.nodes import reader
from gruve.nodes.ports import choose_port, find_ports

FUNCTIONS = '''\
def join(*texts, by=" "): pass
def swap(text, old, new="", *more): pass
def walk(function, items): pass
'''


def read_ports(call):
    module = reader.read(f"{FUNCTIONS}@graph\ndef process(heard, other):\n    made = {call}\n")
    node = module.graphs["process"].nodes["made"]
    return find_ports(node, module.functions[node.title])


class Ports(unittest.TestCase):
    def test_only_what_has_no_other_way_is_needed(self):
        for call, expected in (("join()", {"texts": True, "by": False}),
                               ("join(heard)", {"texts#1": False, "texts": False, "by": False}),
                               ("swap(heard)", {"text": False, "old": True, "new": False, "more": False}),
                               ("swap(heard, *other)", {"text": False, "old": False, "new": False, "more": False,
                                                        "other": False})):
            with self.subTest(call):
                self.assertEqual({port.name: port.is_needed for port in read_ports(call)}, expected)

    def test_a_wire_goes_to_words_that_are_missing_first(self):
        self.assertEqual(choose_port(read_ports("swap()")).name, "text")
        self.assertEqual(choose_port(read_ports("swap(heard)")).name, "old")
        self.assertEqual(choose_port(read_ports("walk()")).name, "items")
        self.assertIsNone(choose_port(read_ports("walk(str.strip, heard)")))
        broken = [port._replace(is_needed=port.name == "items") for port in read_ports("walk(str.strip, gone)")]
        self.assertEqual(choose_port(broken).name, "items")


if __name__ == "__main__":
    unittest.main()
