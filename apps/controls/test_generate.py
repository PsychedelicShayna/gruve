"""The Generate box and the side panels, with a stand-in for NeoPi. No network, display or key."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPointF
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from ...nodes import compiler, mine, store
from .generator import MODELS, Choice
from .visual_editor import VisualEditor

# It writes down the commands it gets, changes the graph file as told, and answers like `npi --mode rpc`.
STAND_IN = """#!{python}
import json, os, pathlib, sys
folder = pathlib.Path(sys.argv[sys.argv.index("--cwd") + 1])
for line in sys.stdin:
    command = json.loads(line)
    with open(os.environ["STAND_IN_LOG"], "a") as log:
        log.write(line)
    if command["type"] != "prompt":
        continue
    graph = folder / "main.graph.coco"
    graph.write_text(os.environ["STAND_IN_GRAPH"])
    print(json.dumps({{"type": "message_end", "message": {{"role": "assistant", "content": [{{"type": "text", "text": "Added one node."}}]}}}}))
    print(json.dumps({{"type": "prompt_result", "id": command["id"], "status": "completed"}}), flush=True)
"""
GRAPH = """from gruve.nodes import *

@node
def process(transcript: str) -> None:
    words = transcript |> strip
    words |> paste
"""
COCONUT = unittest.skipIf(compiler.interpreter() is None, "Coconut is not installed")


class Generate(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.addCleanup(setattr, mine, "_folder", None)
        (self.root / "presets").mkdir()
        program = self.root / "npi"
        program.write_text(STAND_IN.format(python=sys.executable))
        program.chmod(0o700)
        self.log = self.root / "commands"
        self.enterContext(patch.dict(os.environ, GRUVE_NPI=str(program), STAND_IN_LOG=str(self.log), STAND_IN_GRAPH=GRAPH,
                                     XDG_CACHE_HOME=str(self.root / "cache")))
        self.editor = e = VisualEditor(self.root / "presets")
        self.addCleanup(self.close)
        e.resize(1500, 900)
        e.show()
        e.show_document(store.Document(self.root / "presets/journal" / store.ENTRY, store.Graph(), store.catalogue()))
        self.app.processEvents()

    def close(self):
        self.editor.close_generators()
        self.editor.close()
        self.editor.deleteLater()
        self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def ask(self, text, choice):
        self.editor.generate(text, choice)
        for _ in range(300):
            if not self.editor.drafting:
                return
            QTest.qWait(20)
        self.fail("no answer")

    @COCONUT
    def test_the_canvas_gets_what_was_written_and_one_undo_takes_it_back(self):
        sol = next(m for m in MODELS if m.title == "GPT-6.2 Sol")
        self.ask("Paste what I said.", Choice(sol, "low", "-ultra", long=True))
        self.assertEqual(set(self.editor.graph.names), {"words", "pasted"})
        self.assertEqual(self.editor.prompt_box.status.text(), "Added one node.")
        sent = self.log.read_text()
        self.assertIn('"modelId": "gpt-6.2-sol-ultra-900k"', sent)
        self.assertIn('"level": "low"', sent)
        self.assertFalse(self.editor.doc.path.exists())  # Nothing is saved until the person says so.
        self.editor.step_back()
        self.assertEqual(dict(self.editor.graph.names), {})

    def test_the_boxes_offer_only_what_the_model_has(self):
        box = self.editor.prompt_box
        box.model.setCurrentIndex(box.model.findData("zai/glm-5.3"))
        self.assertTrue(box.speed.isHidden())
        self.assertTrue(box.context.isHidden())
        box.model.setCurrentIndex(box.model.findData("openai-codex/gpt-6.2-sol"))
        self.assertEqual([box.speed.itemText(i) for i in range(box.speed.count())], ["Normal", "Fast", "Ultrafast"])
        self.assertFalse(box.context.isHidden())

    def test_showing_a_provider_does_not_change_it_and_its_models_can_be_browsed(self):
        from PySide6.QtCore import Qt
        from ...nodes import Provider
        from ...post import catalog
        listed = [catalog.Entry(name, name) for name in ("neoproxy/claude/claude-opus-5-6", "neoproxy/zai/glm-5.3")]
        self.enterContext(patch.object(catalog, "models", lambda company: listed))
        self.enterContext(patch("gruve.apps.controls.model_list.Lister.ask", lambda *_: False))
        for provider in (Provider.CODEX, Provider.NEOPROXY):
            self.editor.add("endpoint", QPointF(100, 100))
            name = self.editor.selection[0]
            self.editor.alter(self.editor.graph.set(name, "provider", provider, self.editor.specs))
            self.app.processEvents()
            self.assertEqual(self.editor.graph.names[name].values["provider"], provider)
            self.assertEqual(self.editor.properties.fields["provider"].currentText(),
                             "Codex" if provider is Provider.CODEX else "NeoProxy")
        self.editor.properties.browse(name, self.editor.properties.fields["provider"])
        window = self.editor.properties.browser
        rows = lambda: [window.list.item(i).text() for i in range(window.list.count())]  # noqa: E731
        self.assertEqual((window.tab, window.list.isHidden()), ("curated", True))
        self.assertIn("No curated models for NeoProxy", window.empty.text())
        window.tabs.pick("all")
        self.assertEqual([row.split()[0] for row in rows()], ["claude", "zai"])
        window.search.setText("/glm-5\\.[34]/")
        self.assertEqual(rows(), ["zai  /  glm-5.3"])
        window.list.setCurrentRow(0)
        self.assertEqual(window.curating("neoproxy/zai/glm-5.3"), "Add to Curated")
        window.curate("neoproxy/zai/glm-5.3")
        self.assertEqual(rows(), ["★  zai  /  glm-5.3"])
        window.tabs.pick("curated")
        self.assertEqual((rows(), window.empty.isHidden()), (["zai  /  glm-5.3"], True))
        # Kept on disk, and for this provider only.
        self.assertEqual(window.curated.of("NEOPROXY"), ["neoproxy/zai/glm-5.3"])
        self.assertEqual(window.curated.of("CODEX"), [])
        window.list.setCurrentRow(0)
        self.assertTrue(window.insert.isEnabled())
        window.insert.click()
        self.assertEqual(self.editor.graph.names[name].values["model"], "neoproxy/zai/glm-5.3")

    def test_npi_is_found_when_the_path_lacks_the_folder_it_is_installed_in(self):
        from . import generator
        program = self.root / "home/.local/bin/npi"
        program.parent.mkdir(parents=True)
        program.write_text("#!/bin/sh\n")
        with patch.dict(os.environ, HOME=str(self.root / "home"), PATH=str(self.root / "nothing"), GRUVE_NPI=""):
            self.assertIsNone(generator.program())  # Not executable yet.
            program.chmod(0o700)
            self.assertEqual(generator.program(), str(program))

    def test_a_click_on_a_node_asks_for_its_properties(self):
        self.editor.add("text", QPointF(100, 100))
        asked = []
        self.editor.reveal.connect(lambda: asked.append(True))
        self.editor.show_node(self.editor.selection[0])
        self.assertTrue(asked)


if __name__ == "__main__":
    unittest.main()
