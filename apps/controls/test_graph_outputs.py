"""The canvas draws what each node's first line declares: its outputs, its inputs, or what is wrong."""
import os
import unittest
from unittest.mock import patch

try:
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from ...post import signature, syntax
from .graph_canvas import ROW, Canvas

GRAPH = syntax.HEADER + """said = source()
route = node("route.py", said)
log = node("log.py", route["other"])
broken = node("broken.py", said)
join = node("join.py", said, route["roleplay"])
deliver = paste(join)
process = graph()
""" + syntax.FOOTER
FILES = {
    "route.py": "@dataclass\nclass Routes:\n    roleplay: str | None = None\n    other: Transcript | None = None\n"
                "def process(said: Transcript) -> Routes: ...\n",
    "log.py": "def process(said: Transcript) -> None: ...\n",
    "broken.py": "def process(said): return said\n",
    "join.py": "def process(said: Transcript, hint: Transcript | None) -> Transcript: ...\n",
}


class DeclaredOutputs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])

    def setUp(self):
        self.files = dict(FILES)
        self.canvas = Canvas()
        self.canvas.reader = lambda box: signature.read(self.files[box.path])
        self.canvas.resize(900, 600)
        self.canvas.show_diagram(syntax.read(GRAPH).diagram)
        self.addCleanup(self.canvas.deleteLater)

    def test_each_named_output_is_a_dot_and_a_wire_leaves_from_its_own(self):
        route = self.canvas.blocks["route"]
        self.assertEqual(route.ports, ("roleplay", "other"))
        self.assertNotEqual(route.output("roleplay"), route.output("other"))
        ends = {(link.end.box.name, link.wire.port): link.path().pointAtPercent(0) for link in self.canvas.links["route"]
                if link.start is route}
        self.assertEqual(ends["log", "other"], route.mapToScene(route.output("other")))
        self.assertEqual(ends["join", "roleplay"], route.mapToScene(route.output("roleplay")))
        self.assertEqual(route.output_at(route.output("other")), "other")
        self.assertIn("Outputs: roleplay: str, other: Transcript", route.toolTip())

    def test_every_output_is_written_on_the_node_with_its_type(self):
        rows = {name: block.rows for name, block in self.canvas.blocks.items()}
        self.assertEqual(rows, {"said": ("Transcript",), "route": ("roleplay: str", "other: Transcript"),
                                "log": ("None · ends here",), "broken": (), "join": ("Transcript",), "deliver": ()})
        # A node grows so that every line is inside it, and the dot of an output is on its line.
        route = self.canvas.blocks["route"]
        self.assertGreaterEqual(route.height, route.output("other").y() + 6)
        self.assertEqual(route.output("other").y() - route.output("roleplay").y(), ROW)
        self.files["join.py"] = "def process(said: Transcript, hint: str | None) -> float: ...\n"
        self.canvas.show_diagram(syntax.read(GRAPH).diagram)
        self.assertEqual(self.canvas.blocks["join"].rows, ("float",))

    def test_a_node_that_returns_none_has_no_output_to_drag_from(self):
        log = self.canvas.blocks["log"]
        self.assertTrue(log.terminal)
        self.assertIsNone(log.output_at(log.output()))
        self.assertIn("nothing leaves this node", log.toolTip())
        self.assertEqual(self.canvas.blocks["join"].output_at(self.canvas.blocks["join"].output()), "")

    def test_a_node_without_a_return_type_shows_what_to_write(self):
        broken = self.canvas.blocks["broken"]
        text, _ = broken.status()
        self.assertEqual(text, signature.MISSING)
        self.assertTrue(broken.toolTip().startswith(signature.MISSING))
        self.assertIsNone(broken.output_at(broken.output()))

    def test_parameters_name_the_inputs_and_an_edit_is_noticed(self):
        self.assertEqual(self.canvas.blocks["join"].declared.inputs, ("said", "hint"))
        self.assertFalse(self.canvas.stale())
        self.files["broken.py"] = "def process(said) -> Transcript: return said\n"
        self.assertTrue(self.canvas.stale())
        self.canvas.grab()  # Painting every kind of node raises nothing.
