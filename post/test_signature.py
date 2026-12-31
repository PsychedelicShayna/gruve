"""The first line of process is read from the text. Nothing is run."""
import unittest

from .signature import MISSING, Signature, fits, inner, members, read


class Signatures(unittest.TestCase):
    def test_one_input_and_one_output_in_every_spelling(self):
        for returns, kind in (("Transcript", "Transcript"), ("Transcript | None", "Transcript"), ("None | Transcript", "Transcript"),
                              ("\"Transcript\"", "Transcript"), ("post.Transcript", "post.Transcript"),
                              ("Optional[Transcript]", "Transcript"), ("str", "str"), ("bool", "bool"), ("float | None", "float"),
                              ("list[str]", "list[str]"), ("dict[str, float]", "dict[str, float]"), ("Mine", "Mine")):
            with self.subTest(returns):
                self.assertEqual(read(f"async def process(said: Transcript) -> {returns}:\n    return said\n"),
                                 Signature(("said",), ("",), takes=("Transcript",), types=(kind,), returns=kind))

    def test_an_iterator_sends_several_times(self):
        found = read("def process(said: str) -> Iterator[str]:\n    yield said\n")
        self.assertEqual((found.outputs, found.types, found.several), (("",), ("str",), True))
        self.assertFalse(read("def process(said: str) -> list[str]: ...").several)

    def test_none_is_a_terminal_node(self):
        found = read("def process(said) -> None:\n    print(said.text)\n")
        self.assertEqual((found.outputs, found.terminal, found.problem, found.takes), ((), True, "", ("",)))

    def test_a_class_with_fields_names_the_outputs_in_order_with_their_types(self):
        found = read("""from dataclasses import dataclass
@dataclass
class Routes:
    \"\"\"Where it goes.\"\"\"
    roleplay: str | None = None
    score: float = 0
    limit = 3
    kind: ClassVar[str] = "route"
def process(said: Transcript) -> Routes | None:
    return Routes(other=said)
""")
        self.assertEqual((found.outputs, found.named, found.terminal), (("roleplay", "score"), ("roleplay", "score"), False))
        self.assertEqual((found.types, found.returns, found.labels()), (("str", "float"), "Routes", ("roleplay: str", "score: float")))
        self.assertEqual((found.type_of("score"), found.type_of()), ("float", "Routes"))
        plain = read("class Mine:\n    def __init__(self): self.x = 1\ndef process(v) -> Mine: ...")
        self.assertEqual((plain.outputs, plain.labels()), (("",), ("Mine",)))

    def test_parameters_are_the_inputs_with_their_types(self):
        found = read("def process(said: Transcript, hint: 'str | None', more) -> Transcript: ...")
        self.assertEqual((found.inputs, found.takes), (("said", "hint", "more"), ("Transcript", "str | None", "")))

    def test_what_is_written_decides_whether_a_wire_fits(self):
        for sent, wanted, right in (("str", "str", True), ("int", "str", False), ("int", "float", True), ("bool", "", True),
                                    ("Transcript", "str", True), ("str", "Transcript", True), ("Route", "Route | None", True),
                                    ("Route", "Other", False), ("list[str]", "list[str]", True), ("list[str]", "str", False),
                                    ("float", "Any", True), ("post.Transcript", "Transcript", True), ("str", "str | int", True)):
            self.assertEqual(fits(sent, wanted), right, (sent, wanted))
        self.assertEqual((members("Optional[Route]"), inner("list[str] | None")), ({"Route"}, "str"))

    def test_a_missing_return_type_says_what_to_write(self):
        self.assertEqual(read("def process(value):\n    return value\n").problem, MISSING)
        self.assertIn("process takes what arrives as its parameter", read("def process() -> None: ...").problem)
        self.assertFalse(read("def process(value):\n    return value\n").terminal)

    def test_a_file_without_process_has_no_signature(self):
        self.assertIsNone(read("said = source()\nprocess = graph()\n"))
        self.assertIsNone(read("def transform(text: str) -> str: return text"))
        self.assertIsNone(read("def process("))
