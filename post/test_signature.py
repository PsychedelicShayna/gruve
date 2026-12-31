"""The first line of process is read from the text. Nothing is run."""
import unittest

from .signature import MISSING, Signature, read


class Signatures(unittest.TestCase):
    def test_one_input_and_one_output_in_every_spelling(self):
        for returns in ("Transcript", "Transcript | None", "None | Transcript", "list[Transcript]",
                        "tuple[Transcript, ...]", "\"Transcript\"", "post.Transcript", "Optional[Transcript]"):
            with self.subTest(returns):
                self.assertEqual(read(f"async def process(said: Transcript) -> {returns}:\n    return said\n"),
                                 Signature(("said",), ("",)))

    def test_none_is_a_terminal_node(self):
        found = read("def process(said) -> None:\n    print(said.text)\n")
        self.assertEqual((found.outputs, found.terminal, found.problem), ((), True, ""))

    def test_an_outputs_class_names_the_outputs_in_order(self):
        found = read("""from gruve.post import Outputs, Transcript
class Routes(Outputs):
    \"\"\"Where it goes.\"\"\"
    roleplay: Transcript | None = None
    other: Transcript | None = None
    limit = 3
def process(said: Transcript) -> Routes:
    return Routes(other=said)
""")
        self.assertEqual((found.outputs, found.named, found.terminal), (("roleplay", "other"), ("roleplay", "other"), False))

    def test_parameters_are_the_inputs(self):
        self.assertEqual(read("def process(said: Transcript, hint: Transcript | None) -> Transcript: ...").inputs,
                         ("said", "hint"))

    def test_a_missing_or_unreadable_return_type_says_what_to_write(self):
        self.assertEqual(read("def process(value):\n    return value\n").problem, MISSING)
        self.assertIn("process returns str, which the graph cannot draw", read("def process(v) -> str: ...").problem)
        self.assertIn("class R has no outputs", read("class R(Outputs): pass\ndef process(v) -> R: ...").problem)
        self.assertIn("process returns R, which the graph cannot draw", read("class R: a: int = 1\ndef process(v) -> R: ...").problem)
        self.assertIn("process takes the transcript as its parameter", read("def process() -> None: ...").problem)
        self.assertFalse(read("def process(value):\n    return value\n").terminal)

    def test_a_file_without_process_has_no_signature(self):
        self.assertIsNone(read("said = source()\nprocess = graph()\n"))
        self.assertIsNone(read("def transform(text: str) -> str: return text"))
        self.assertIsNone(read("def process("))
