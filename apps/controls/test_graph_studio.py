"""Exercise the native controls with a real Python worker and synthetic dictation only."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPoint, QPointF, QRect, Qt
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QApplication
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from ...post import studio, syntax
from ...post.diagram import Wire
from ...service.pipeline import Home
from .graph_reference import ModelDialog, at_cursor, calls, definition
from .graph_studio import Studio
from .launcher_stand_in import Recorder
from .session import Session
from .ui import Shell


class Workspace(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)

    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(root/"config")
        self.home.ensure()
        self.home.select_preset("cleanup-haiku")
        self.files = self.home.presets
        self.session = Session(self.home, root/"run", root/"state"/"recording.json")
        self.session.state.parent.mkdir(exist_ok=True)
        self.session.state.write_text("{}")
        self.session.run = self.inline
        self.recorder = Recorder(self.session)
        self.shell = Shell(self.session)
        self.shell.screen_area = QRect(0, 0, 992, 823)
        from .script_editor import services
        services(self.shell).wants_vim = False
        self.shell.open(Studio)
        self.shell.show()
        self.page = self.shell.current
        self.addCleanup(self.close)
        self.settle()

    def inline(self, task, done=None, *, finally_=None, failed=None, **kwargs):
        try:
            result = task()
        except (OSError, ValueError, RuntimeError) as error:
            (failed or self.shell.warn)(str(error))
        else:
            if done:
                done(result)
        finally:
            if finally_:
                finally_()

    def settle(self):
        for _ in range(4):
            self.app.processEvents()
            self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def close(self):
        self.page.confirm = lambda *_: True
        self.shell.close()
        self.shell.deleteLater()
        self.settle()

    def copy(self, demo="inbox"):
        self.page.file_action("example", demo)
        self.assertTrue(self.page.doc.readonly)
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("Notebook", True)):
            self.page.save_button.click()
        self.settle()
        self.assertEqual(self.page.doc.path, self.files/"Notebook"/"main.post.py")
        self.assertFalse(self.page.doc.readonly)
        return self.page

    def test_private_run_shows_wire_values_and_never_changes_live_settings(self):
        p = self.page
        self.assertEqual(p.doc.owner, "cleanup-haiku")
        self.assertEqual(p.source.doc.path, self.files / "cleanup-haiku" / "10-cleanup.py")
        self.assertEqual(p.source.tabs.tabText(1), "system-prompt.md")
        p.file_action("example", "inbox")
        p.bench.go.click()
        self.assertIn("pencil", p.bench.output.toPlainText())
        p.diagram_action("pick", ("notes", 0))
        self.assertIn("hand drawn", p.bench.output.toPlainText())
        self.assertNotIn("pencil", p.bench.output.toPlainText())
        p.bench.details.click()
        self.assertIn('"position": 2', p.bench.output.toPlainText())
        p.bench.input.setPlainText("Another note")
        self.assertFalse(p.bench.copy.isEnabled())
        self.assertFalse(p.canvas.receipts)
        self.assertFalse(self.recorder.sent)
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_previews_follow_the_test_panel_and_stay_out_of_tooltips(self):
        p = self.page
        p.file_action("example", "inbox")
        p.bench.input.setPlainText("Return tomorrow. Blue   pencil. Call today.")
        p.bench.go.click()
        labels = lambda: {key: text for key, (text, _) in p.canvas.receipts.items()}
        self.assertEqual(labels()["notes"], "Note · Blue pencil.")
        self.assertEqual(labels()["dates"], "1/2  Calendar · Return tomorrow.")
        self.assertNotIn("notes/format_line", labels())
        self.assertIn("2 values", p.canvas.blocks["dates"].toolTip())
        self.assertNotIn("Blue", p.canvas.blocks["notes"].toolTip())
        p.test.click()
        self.assertFalse(labels())
        p.arrange_nodes()
        p.bench.results.emit(p.bench.reply["events"])  # A background run can also finish while hidden.
        self.assertFalse(labels())
        p.test.click()
        self.assertEqual(labels()["notes"], "Note · Blue pencil.")
        p.bench.input.setPlainText("Fresh text")
        self.assertFalse(labels())
        self.assertNotIn("2 values", p.canvas.blocks["dates"].toolTip())

    def test_short_previews_keep_fields_private_and_distinguish_zero_results(self):
        p = self.page
        p.file_action("example", "inbox")
        events = [{"name": name, "state": "value", "text": value, "data": {"hidden": "private"}}
                  for name, value in (("said", "abc" * 400), ("notes", ""), ("dates", None))]
        events.extend({"name": key, "state": "done"} for key in p.canvas.blocks)
        p.canvas.receipts_for(events)
        labels = {key: text for key, (text, _) in p.canvas.receipts.items()}
        self.assertEqual(labels["dates"], "No text")
        self.assertEqual(labels["notes"], "Empty text")
        self.assertEqual(labels["sort"], "No output")
        self.assertLess(len(labels["said"]), 180)
        self.assertNotIn("private", repr(labels))

    def test_wire_focuses_the_assignment_and_non_callable_files_stay_in_the_tree(self):
        p = self.copy()
        script = self.files / "standalone.py"
        script.write_text("print('A script without a function')\n")
        p.refresh()
        p.diagram_action("pick", ("dates", 0))
        self.settle()
        self.assertIs(p.source.doc, p.doc)
        row = p.source.code.surface.find_caret_place()[0]
        self.assertTrue(p.doc.source.splitlines()[row].startswith("dates = "))
        self.assertIn(script, p.sidebar.tree.items)
        self.assertFalse(p.is_node(p.sidebar.tree.items[script].entry))
        self.assertTrue(p.is_node(p.sidebar.tree.items[p.node_path(p.canvas.diagram.names["dates"])].entry))

    def test_edit_an_arrival_from_a_wire_save_and_select_the_program(self):
        p = self.copy()
        p.diagram_action("pick", ("dates", 0))
        p.inputs.rule.setCurrentIndex(p.inputs.rule.findData("first"))
        p.inputs.rule.activated.emit(p.inputs.rule.currentIndex())
        self.assertIn("when='first'", p.doc.source)
        self.assertTrue(p.doc.dirty)
        self.assertFalse(p.apply_button.isEnabled())
        p.undo.click()
        self.assertNotIn("when='first'", p.doc.source)
        p.redo.click()
        p.save_button.click()
        self.assertEqual(p.doc.path.read_text(), p.doc.source)
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        p.bench.go.click()
        self.assertNotIn("pencil", p.bench.output.toPlainText())
        p.apply_button.click()
        self.assertEqual(self.home.preset(), p.doc.name)
        self.assertEqual(self.home.resolve().step_info[0]["kind"], "graph")

    def test_selection_never_moves_nodes_or_changes_zoom(self):
        p = self.page
        p.visit(studio.make_processor(self.home, "Journal"))
        p.layout_mode("graph")
        self.settle()
        v = p.canvas
        v.scene().clearSelection()
        self.settle()
        before = v.positions()
        for scale in (1, .77, .64):
            v.zoom(scale)
            self.settle()
            view = v.viewportTransform()
            for name, block in v.blocks.items():
                point = v.mapFromScene(block.mapToScene(QPointF(67, 39)))
                for button in (Qt.LeftButton, Qt.RightButton):
                    QTest.mousePress(v.viewport(), button, pos=point)
                    self.settle()
                    QTest.mouseMove(v.viewport(), point + QPoint(1, 1))
                    QTest.mouseRelease(v.viewport(), button, pos=point + QPoint(1, 1))
                    self.settle()
                    self.assertEqual(before, v.positions(), name)
                    self.assertEqual(view, v.viewportTransform(), name)
                    self.assertFalse(p.layout_path(p.doc).exists())
        v.fit()
        self.settle()
        self.assertGreater(v.transform().m11(), view.m11())
        for block in v.blocks.values():
            self.assertTrue(v.viewport().rect().contains(v.mapFromScene(block.sceneBoundingRect()).boundingRect()))

    def test_mouse_move_and_wire_round_trip(self):
        p = self.copy()
        v = p.canvas
        block = v.blocks["notes"]
        start = v.mapFromScene(block.mapToScene(QPointF(70, 43)))
        end = start + QPoint(-24, 18)
        before = block.pos()
        source = p.doc.source
        QTest.mousePress(v.viewport(), Qt.LeftButton, pos=start)
        QTest.mouseMove(v.viewport(), end)
        QTest.mouseRelease(v.viewport(), Qt.LeftButton, pos=end)
        self.settle()
        self.assertNotEqual(before, block.pos())
        self.assertEqual(source, p.doc.source)
        self.assertTrue(p.layout_path(p.doc).is_file())
        self.assertEqual(self.session.state.read_text(), "{}")
        origin = v.blocks["said"]
        start = v.mapFromScene(origin.mapToScene(origin.output()))
        end = v.mapFromScene(block.mapToScene(block.input()))
        QTest.mousePress(v.viewport(), Qt.LeftButton, pos=start)
        QTest.mouseMove(v.viewport(), end)
        QTest.mouseRelease(v.viewport(), Qt.LeftButton, pos=end)
        self.settle()
        self.assertEqual(syntax.read(p.doc.source).diagram.names["notes"].wires,
                         (Wire("sort", "note"), Wire("said")))
        self.assertEqual(p.doc.focus, ("notes", 1))
        p.inputs.cut.click()
        self.assertEqual(syntax.read(p.doc.source).diagram.names["notes"].wires, (Wire("sort", "note"),))
        p.diagram_action("connect", ("notes", "sort"))
        self.assertIn("back into itself", self.shell.footer.text())

    def test_saving_preserves_automatic_flow_until_a_node_is_dragged(self):
        p = self.page
        p.visit(studio.make_processor(self.home, "Journal"))
        count, summary = self.files / "count.py", self.files / "summary.py"
        for path in (count, summary):
            path.write_text(studio.STARTER)
        p.attach(count, origin="said")
        p.save()
        self.settle()
        p.doc.focus = "deliver"
        p.attach(summary)
        self.assertLess(p.canvas.blocks["summary"].x(), p.canvas.blocks["deliver"].x())
        self.assertFalse(p.layout_path(p.doc).exists())
        p.canvas.blocks["count"].moveBy(17, 35)
        p.moved()
        manual = p.canvas.positions()
        p.save()
        p.reload_unchanged()
        self.assertEqual(p.canvas.positions(), manual)
        p.arrange_nodes()
        p.reload_unchanged()
        self.assertFalse(p.doc.positions)
        self.assertNotEqual(p.canvas.positions(), manual)
        # Opening a default layout written by an older Studio also permits reflow.
        p.moved()
        self.assertTrue(p.doc.positions)
        p.reload_unchanged()
        self.assertFalse(p.doc.positions)

    def test_a_local_function_becomes_a_real_node_and_is_saved_independently(self):
        p = self.page
        function = self.files/"clean.py"
        function.write_text(studio.NEW_FUNCTION)
        p.open_processor(None)
        p.sidebar.action.emit("attach", function)
        self.assertEqual(p.canvas.diagram.names["deliver"].wires, (Wire("clean"),))
        p.bench.load("  Test me    ")
        p.bench.go.click()
        self.assertEqual(p.bench.output.toPlainText(), "Test me")
        self.assertFalse(p.doc.path.exists())
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("Quick notes", True)):
            p.save_button.click()
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(p.doc.path.name, "Quick notes.post.py")
        self.assertEqual(p.doc.path.read_text(), p.doc.source)

    def test_wire_to_new_function_retains_the_existing_paste_and_returns_to_the_draft(self):
        p = self.page
        p.open_processor(None)
        original = p.doc
        p.canvas.blocks["deliver"].setSelected(True)
        point = p.canvas.blocks["deliver"].sceneBoundingRect().center()
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("stats", True)):
            p.new_document("function", add_to=original, origin="said", point=point)
        self.assertEqual(p.source.doc.path.name, "stats.py")
        self.assertIs(p.doc, original)
        self.assertTrue(p.canvas.isVisible())
        self.assertTrue(p.source.isVisible())
        for _ in range(100):
            if not p.busy:
                break
            QTest.qWait(20)
        self.assertIs(p.doc, original)
        self.assertEqual(p.canvas.diagram.names["deliver"].wires, (Wire("said"),))
        self.assertEqual(p.canvas.diagram.names["stats"].wires, (Wire("said"),))
        self.assertEqual(p.canvas.diagram.returns, ("deliver", "stats"))
        self.assertIn("process = graph()", p.doc.source)
        self.assertFalse(p.canvas.blocks["stats"].collidesWithItem(p.canvas.blocks["deliver"]))

    def test_paste_can_feed_another_function_without_rewriting_the_request(self):
        p = self.page
        p.open_processor(None)
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("audit", True)):
            p.new_document("function", add_to=p.doc, origin="deliver")
        self.settle()
        self.assertEqual(p.canvas.diagram.names["audit"].wires, (Wire("deliver"),))
        self.assertEqual(p.canvas.diagram.names["deliver"].wires, (Wire("said"),))
        self.assertIn("process = graph()", p.doc.source)
        self.assertFalse(p.inputs.out.isVisible())

    def test_refusing_a_fork_insert_does_not_leave_a_file(self):
        p = self.copy()
        self.assertEqual(p.doc.focus, "sort")
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("greet", True)):
            p.safe(lambda: p.new_document("function", add_to=p.doc))
        self.assertIn("wire", self.shell.footer.text())
        self.assertFalse((self.files / "greet.py").exists())
        self.assertFalse(p.doc.dirty)

    def test_new_function_and_insert_edge_succeed_or_fail_together(self):
        p = self.page
        p.visit(studio.make_processor(self.home, "Journal"))
        before = p.doc.source
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText", return_value=("greet", True)):
            with patch.object(studio, "insert", side_effect=ValueError("cannot attach")):
                with self.assertRaisesRegex(ValueError, "cannot attach"):
                    p.new_document("function", add_to=p.doc)
            self.assertFalse((self.files / "greet.py").exists())
            with patch("gruve.post.library.save", side_effect=OSError("full")):
                with self.assertRaisesRegex(OSError, "full"):
                    p.new_document("function", add_to=p.doc)
            self.assertEqual(p.doc.source, before)
            p.new_document("function", add_to=p.doc)
            self.assertEqual(p.source.doc.path, self.files / "Journal" / "greet.py")
            self.assertEqual(p.source.doc.source, p.source.doc.path.read_text())
            self.assertIn("greet.py", p.doc.source)

    def test_the_next_new_file_belongs_to_the_folder_just_created(self):
        p = self.page
        p.sidebar.reveal(self.files)
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getText",
                   side_effect=[("functions", True), ("greet", True)]):
            p.file_action("new", "folder")
            self.settle()
            p.file_action("new", "function")
        self.assertEqual(p.doc.path, self.files / "functions" / "greet.py")
        self.assertTrue(p.doc.path.is_file())

    def test_shift_and_control_move_several_files_without_switching_the_document(self):
        p = self.page
        tree = p.sidebar.tree
        group = self.files / "Archive"
        group.mkdir()
        paths = [self.files / f"note-{i}.txt" for i in range(4)]
        for item in paths:
            item.write_text(item.name)
        p.refresh()
        self.settle()

        def click(path, modifier=Qt.NoModifier):
            item = tree.items[path]
            tree.scrollToItem(item)
            self.settle()
            QTest.mouseClick(tree.viewport(), Qt.LeftButton, modifier, tree.visualItemRect(item).center())
            self.settle()

        click(paths[0])
        doc = p.doc
        click(paths[2], Qt.ShiftModifier)
        self.assertEqual({e.path for e in tree.selection()}, set(paths[:3]))
        click(paths[1], Qt.ControlModifier)
        QTest.keyRelease(tree, Qt.Key_Control)
        self.assertEqual({e.path for e in tree.selection()}, {paths[0], paths[2]})
        self.assertIs(p.doc, doc)
        p.confirm = lambda *_: True
        with patch("gruve.apps.controls.graph_actions.QInputDialog.getItem", return_value=("presets/Archive", True)):
            p.file_action("choose-folder", tree.selection())
        self.settle()
        self.assertEqual({p.name for p in group.iterdir()}, {paths[i].name for i in (0, 2)})
        self.assertTrue(paths[1].exists())
        self.assertTrue(paths[3].exists())
        self.assertEqual(p.doc.path, group/paths[0].name)

    def test_copy_post_processor_then_edit_the_visible_model_and_prompt(self):
        from .pipelines import Pipelines
        self.shell.open(Pipelines, "cleanup-haiku")
        picker = self.shell.current
        self.settle()
        self.assertEqual(picker.picker.names(), self.home.processor_names())
        with patch("gruve.apps.controls.pipelines.QInputDialog.getText", return_value=("Luna notes", True)):
            picker.duplicate.click()
        self.settle()
        page = self.shell.current
        self.assertIsInstance(page, Studio)
        self.assertEqual(page.doc.path, self.files / "Luna notes" / "main.post.py")
        self.assertEqual(page.source.doc.path, page.doc.path.parent / "10-cleanup.py")
        self.assertIn("claude-haiku", page.source.model.text())
        call, = calls(page.source.code.text())
        dialog = ModelDialog(page, call)
        self.assertTrue(dialog.provider.isEnabled())
        dialog.provider.setCurrentText("openai")
        changed = call.rewrite(page.source.code.text(), dialog.options())
        self.assertIn("model='gpt-6-luna'", changed)
        self.assertIn("tier='priority'", changed)
        self.assertIn("instructions(__file__, 'system-prompt.md')", changed)
        self.assertNotIn("thinking=", changed)
        page.source.code.replace_all(changed)
        self.settle()
        page.source.tabs.setCurrentIndex(2)
        self.settle()
        self.assertEqual(page.source.doc.path.name, "system-prompt.md")
        page.save()
        self.assertEqual((page.doc.path.parent/"10-cleanup.py").read_text(), changed)
        self.assertIn("anthropic", (self.files/"cleanup-haiku"/"10-cleanup.py").read_text())
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_node_reselection_reads_external_changes_but_protects_a_draft(self):
        p = self.page
        p.visit(studio.make_processor(self.home, "Journal"))
        self.settle()
        code = self.files / "Journal" / "edit.py"

        def reselect():
            p.file_action("browse", p.doc.path)
            p.file_action("browse", code)
            self.settle()

        changed = "def process(v): return v.map(str.upper)\n"
        code.write_text(changed)
        reselect()
        self.assertEqual(p.source.code.text(), changed)
        draft = changed.replace("upper", "title")
        p.source.code.replace_all(draft)
        self.settle()
        code.write_text(studio.STARTER)
        reselect()
        self.assertEqual(p.source.code.text(), draft)
        p.save()
        self.assertIn("Duplicate", self.shell.footer.text())
        self.assertEqual(code.read_text(), studio.STARTER)

    def test_unsaved_prompt_read_directly_from_disk_cannot_give_a_misleading_test_result(self):
        p = self.page
        disk = ("from pathlib import Path\ndef process(value):\n"
                "    return value.with_text(Path(__file__).with_suffix('.md').read_text())\n")
        graph = studio.make_processor(self.home, "Journal", source=disk)
        prompt = graph.path.parent / "edit.md"
        prompt.write_text("before")
        p.visit(graph)
        self.settle()
        p.file_action("browse", prompt)
        p.source.code.replace_all("after")
        self.settle()
        p.bench.load("some words")
        p.test_file()
        self.assertIn("Save edit.md", self.shell.footer.text())
        self.assertNotIn("before", p.bench.output.toPlainText())
        p.save()
        p.test_file()
        self.assertEqual(p.bench.output.toPlainText(), "after")

    def test_a_changed_file_does_not_overwrite_the_outside_edit(self):
        p = self.copy()
        p.diagram_action("remove", "dates")
        p.doc.path.write_text("# Out of date")
        p.save_button.click()
        self.assertIn("changed on disk", self.shell.footer.text())
        self.assertEqual(p.doc.path.read_text(), "# Out of date")
        self.assertTrue(p.doc.dirty)
        self.assertFalse(p.busy)

    def test_source_and_canvas_reuse_the_same_file_no_execution_on_view(self):
        from .script_editor import services
        services(self.shell).wants_vim = False
        p = self.copy()
        p.display_selection(p.doc.path)
        p.layout_mode("source")
        p.source.code.set_vim(False)
        self.settle()
        self.assertTrue(p.page.isHidden())
        self.assertEqual(p.doc.source.count("serial"), 1)
        p.source.code.replace_all(p.doc.source.replace("serial", "first"))
        self.settle()
        p.sync_diagram()
        p.layout_mode("split")
        self.assertTrue(p.doc.graph)
        self.assertEqual(p.canvas.diagram.names["dates"].when, "first")
        self.assertTrue(p.doc.dirty)
        p.diagram_action("open", "notes")
        self.assertEqual(p.doc.path.name, "line.post.py")
        self.assertTrue(p.doc.graph)
        p.previous()
        self.assertTrue(p.doc.dirty)
        self.assertEqual(p.canvas.diagram.names["dates"].when, "first")
        self.assertFalse(self.recorder.sent)

    def test_source_form_is_local_to_the_recognized_constructor(self):
        self.assertEqual(calls(studio.NEW_FUNCTION), ())
        line = "    model = Model('openai', name='gpt-6-luna', tier='priority')"
        source = "from gruve.post import Model\nif True:\n" + line + "\n"
        call = at_cursor(source, 2, 14)
        dialog = ModelDialog(self.page, call)
        dialog.provider.setCurrentText("anthropic")
        updated = call.rewrite(source, dialog.options())
        self.assertEqual(calls(updated)[0].options["provider"], "anthropic")
        self.assertIn("claude-haiku-5-5", updated)
        self.assertEqual(calls("m = Model('openai', name_from_env())"), ())
        self.assertEqual(calls("from another import Model\n" + line.strip()), ())
        self.assertEqual(calls(source + "Model = something_else\n"), ())
        alias = source.replace("import Model", "import Model as Pick").replace("Model(", "Pick(")
        self.assertEqual(calls(alias)[0].rewrite(alias, dialog.options()), updated.replace(
            "import Model", "import Model as Pick").replace("Model(", "Pick("))
        adapter = (self.files / "cleanup-haiku" / "10-cleanup.py").read_text()
        call, = calls(adapter)
        self.assertEqual(call.rewrite(adapter, ModelDialog(self.page, call).options()), adapter)
        self.assertEqual(definition("ask")[0].name, "models.py")

    def test_model_form_offers_appropriate_providers_for_scores_and_text(self):
        def providers(dialog):
            return [dialog.provider.itemText(i) for i in range(dialog.provider.count())]
        text = ModelDialog(self.page, calls(studio.NEW_MODEL)[0])
        self.assertEqual(providers(text), ["openai", "anthropic", "openrouter"])
        text.provider.setCurrentText("openrouter")
        self.assertEqual(text.model.findText("typesafe/jev-1.16"), -1)
        self.assertEqual(text.model.currentText(), "openai/gpt-6-luna")
        scoring, = calls(studio.NEW_SCORE)
        dialog = ModelDialog(self.page, scoring)
        self.assertEqual(providers(dialog), ["openai", "openrouter"])
        self.assertEqual(dialog.options(), {"provider": "openai", "model": "gpt-6-luna"})
        dialog.provider.setCurrentText("openrouter")
        modified = scoring.rewrite(studio.NEW_SCORE, dialog.options())
        self.assertIn("typesafe/jev-1.16", modified)
        self.assertNotIn("effort=", modified)
        dialog.provider.setCurrentText("openai")
        self.assertEqual(dialog.model.count(), 1)
        self.assertEqual(dialog.model.currentText(), "gpt-6-luna")

    def test_decisions_keep_their_own_menu_in_a_mixed_file(self):
        source = """from gruve.post import Model, DecisionModel, score, ask
editor = Model("openrouter", "openai/gpt-6-luna")
classifier = DecisionModel("openrouter", "typesafe/jev-1.16")
"""
        editor, classifier = calls(source)
        self.assertEqual((editor.operation, classifier.operation), ("ask", "score"))
        dialog = ModelDialog(self.page, classifier)
        self.assertEqual(dialog.model.count(), 1)
        self.assertEqual(dialog.model.currentText(), "typesafe/jev-1.16")
        self.assertEqual(classifier.rewrite(source, dialog.options()), source)
        dialog.provider.setCurrentText("openai")
        rewritten = classifier.rewrite(source, dialog.options())
        self.assertIn("DecisionModel('openai', 'gpt-6-luna')", rewritten)
        self.assertEqual(calls(rewritten)[0], editor)

    def test_create_edit_test_and_save_linked_code_without_leaving_the_graph(self):
        p = self.page
        p.sidebar.create.click()
        p.creator.name.setText("My notes")
        self.assertTrue(p.creator.location.text().endswith("presets/My notes"))
        self.assertEqual(p.creator.entry.text(), "main.post.py")
        self.assertEqual(p.creator.function.text(), "edit.py")
        p.creator.create.click()
        self.settle()
        graph, code = self.files/"My notes"/"main.post.py", self.files/"My notes"/"edit.py"
        self.assertEqual(p.doc.path, graph)
        self.assertEqual(p.source.doc.path, code)
        self.assertIn(code.name, graph.read_text())
        self.assertEqual(p.source.code.text(), code.read_text())
        p.source.code.replace_all("def process(value): return value.map(str.title)\n")
        self.settle()
        p.bench.load("test input")
        p.test_file()
        self.assertEqual(p.bench.output.toPlainText(), "Test Input")
        self.assertEqual(code.read_text(), studio.STARTER)
        self.assertFalse(p.apply_button.isEnabled())
        p.canvas.scene().clearSelection()
        p.canvas.blocks["said"].setSelected(True)
        self.settle()
        self.assertEqual(p.source.doc.path, graph)
        p.canvas.scene().clearSelection()
        p.canvas.blocks["edit"].setSelected(True)
        self.settle()
        self.assertEqual(p.source.doc.path, code)
        self.assertIn("str.title", p.source.code.text())
        p.save()
        self.assertIn("str.title", code.read_text())
        self.assertTrue(p.apply_button.isEnabled())
        p.apply_button.click()
        self.assertEqual(self.home.preset(), graph.parent.name)

    def test_follow_node_files_keep_an_unrelated_edit_out_of_save_and_reload_just_the_open_file(self):
        p = self.page
        first = studio.make_processor(self.home, "Journal")
        second = studio.make_processor(self.home, "Letters")
        p.refresh()
        p.visit(first)
        self.settle()
        code = self.files / "Journal" / "edit.py"
        p.source.code.replace_all("def process(v): return v.map(str.title)\n")
        self.settle()
        p.source.tabs.setCurrentIndex(0)
        self.settle()
        self.assertIs(p.source.doc, first)
        p.file_action("browse", code)
        self.assertIs(p.doc, first)
        self.assertEqual(p.source.doc.path, code)
        p.canvas.scene().clearSelection()
        p.canvas.blocks["said"].setSelected(True)
        self.settle()
        self.assertIs(p.source.doc, first)
        self.assertIn("Unsaved", p.tag.text())
        self.assertFalse(p.apply_button.isEnabled())
        p.file_action("browse", second.path)
        self.assertFalse(p.save_button.isEnabled())
        self.assertTrue(p.apply_button.isEnabled())
        p.previous()
        p.sidebar.tree.itemClicked.emit(p.sidebar.tree.items[code], 0)
        self.settle()
        self.assertIs(p.doc, first)
        self.assertEqual(p.canvas.selected_key(), "edit")
        self.assertIn("str.title", p.source.code.text())
        p.confirm = lambda *_: True
        p.reload_file()
        self.assertIs(p.doc, first)
        self.assertEqual(p.source.code.text(), studio.STARTER)
        self.assertFalse(p.save_button.isEnabled())
        self.assertTrue(p.apply_button.isEnabled())

    def test_can_leave_a_half_typed_binding_and_fix_it_later(self):
        p = self.page
        first = studio.make_processor(self.home, "Journal")
        other = p.doc
        p.visit(first)
        p.display_selection(first.path)
        incomplete = first.source + "broken = (\n"
        p.source.code.replace_all(incomplete)
        self.settle()
        p.sync_diagram()
        self.assertTrue(p.page.isHidden())
        self.assertFalse(p.bench.go.isEnabled())
        p.visit(other)
        p.previous()
        self.settle()
        self.assertIs(p.doc, first)
        self.assertEqual(p.source.code.text(), incomplete)
        self.assertTrue(p.page.isHidden())
        p.source.code.replace_all("#!/usr/bin/env python3\ndef process(value): return value\n")
        self.settle()
        p.sync_diagram()
        self.assertIn("paste", p.drawing_error)
        self.assertFalse(p.bench.go.isEnabled())
        p.source.code.replace_all(first.original)
        self.settle()
        p.sync_diagram()
        self.assertFalse(p.page.isHidden())
        self.assertTrue(p.bench.go.isEnabled())
        self.assertIn("edit", p.canvas.blocks)

    def test_new_shortcut_from_prompt_keeps_the_open_file_intact(self):
        p = self.page
        p.source.tabs.setCurrentIndex(1)
        self.settle()
        prompt = p.source.doc
        self.assertEqual(prompt.path.name, "system-prompt.md")
        surface = p.source.code.surface
        surface.setFocus()
        QTest.keyClick(surface, Qt.Key_N, Qt.ControlModifier | Qt.ShiftModifier)
        self.settle()
        self.assertTrue(p.creating())
        self.assertTrue(p.creator.name.hasFocus())
        p.creator.name.setText("Meeting notes")
        QTest.keyClick(p.creator.name, Qt.Key_N, Qt.ControlModifier | Qt.ShiftModifier)
        self.settle()
        self.assertEqual(p.creator.name.text(), "Meeting notes")
        p.creator.cancel.click()
        self.assertIs(p.source.doc, prompt)
        self.assertEqual(p.source.code.text(), prompt.original)

    def test_race_starter_opens_two_real_functions_and_one_shared_prompt(self):
        p = self.page
        p.sidebar.create.click()
        p.creator.start.setCurrentIndex(p.creator.start.findData("race"))
        self.assertTrue(p.creator.location.text().endswith("presets/First clean reply"))
        self.assertEqual(p.creator.entry.text(), "main.post.py")
        self.assertIn("Anthropic", p.creator.description.text())
        p.creator.create.click()
        self.settle()
        self.assertEqual(p.doc.path, self.files/"First clean reply"/"main.post.py")
        self.assertEqual(p.canvas.diagram.names["deliver"].when, "race")
        self.assertEqual(p.source.doc.path.name, "luna.py")
        self.assertIn(p.doc.path.parent/"clean.md", p.source_paths)
        p.browse(p.doc.path.parent/"haiku.py")
        self.assertEqual(p.source.doc.path.name, "haiku.py")
        self.assertIn(p.doc.path.parent/"clean.md", p.source_paths)
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_first_usable_reply_can_add_an_editable_delayed_original(self):
        page = self.page
        page.sidebar.create.click()
        create = page.creator
        create.start.setCurrentIndex(create.start.findData("race"))
        self.assertTrue(create.timeout.isVisible())
        self.assertFalse(create.delay.isEnabled())
        create.fallback.click()
        self.assertTrue(create.delay.isEnabled())
        create.delay.setValue(1.25)
        self.assertIn("original.py", create.function.text())
        create.create.click()
        self.settle()
        self.assertEqual(len(page.canvas.diagram.names["deliver"].wires), 3)
        page.browse(page.doc.path.parent/"original.py")
        self.assertIn("asyncio.sleep(1.25)", page.source.code.text())
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_assist_previews_changes_then_tests_manual_edits_before_save(self):
        import json
        p = self.page
        p.visit(studio.make_processor(self.home, "Journal"))
        p.assist_button.click()
        a = p.assist
        self.settle()
        self.assertTrue(a.isVisible())
        self.assertFalse(p.bench.isVisible())
        self.assertEqual(a.scope.currentText(), "Only edit.py")
        a.scope.setCurrentIndex(1)
        a.input.setPlainText("Add a title after tidying spaces.")
        reply = json.dumps(dict(summary="Add the editable title in heading.py.", files={
            "Journal/main.post.py": syntax.HEADER + """said = source()
tidy = node("edit.py", said)
heading = node("heading.py", tidy)
deliver = paste(heading)
process = graph()
""" + syntax.FOOTER,
            "Journal/heading.py": 'def process(v): return v.with_text("Title · " + v.text)\n',
        }))
        with patch("gruve.post.models.ask", return_value=reply) as call:
            a.preview.click()
            self.settle()
            call.assert_not_called()
            self.assertTrue(a.reader.isVisible())
            self.assertIn("2 files", a.reader.count.text())
            self.assertIn("source()", a.reader.source.toPlainText())
            a.reader.send.click()
            self.settle()
            call.assert_awaited_once()
        heading = self.files/"Journal"/"heading.py"
        self.assertFalse(heading.exists())
        self.assertFalse(p.doc.dirty)
        a.review.click()
        self.settle()
        self.assertIn("+heading =", a.reader.source.toPlainText())
        a.reader.files.setCurrentRow(1)
        self.assertIn("+def process", a.reader.source.toPlainText())
        a.reader.accept.click()
        self.settle()
        self.assertIn("heading", p.canvas.diagram.names)
        self.assertTrue(p.docs[heading].pending)
        self.assertIn("draft", p.sidebar.tree.items[heading].text(0))
        p.browse(heading)
        self.settle()
        self.assertIs(p.source.doc, p.docs[heading])
        p.source.code.replace_all(p.source.code.text().replace("Title", "Chapter"))
        p.test.click()
        p.bench.input.setPlainText("Violet   book")
        p.bench.go.click()
        self.settle()
        self.assertEqual(p.bench.output.toPlainText(), "Chapter · Violet book")
        self.assertFalse(heading.exists())
        self.assertTrue(p.save_button.isEnabled())
        p.assist_button.click()
        a.input.setPlainText("Which step does the cleanup?")
        with patch("gruve.post.models.ask", return_value=json.dumps(dict(summary="tidy", files={}))) as call:
            a.preview.click()
            a.reader.send.click()
            self.settle()
            payload = json.loads(call.await_args.args[1])
            self.assertIn("Chapter", payload["files"]["Journal/heading.py"])
            self.assertIn("Add a title", payload["previous"][0])
            a.review.click()
            self.assertTrue(a.reader.accept.isHidden())
            a.reader.reject.click()
        p.save_button.click()
        self.settle()
        self.assertIn("Chapter", heading.read_text())
        self.assertNotIn("draft", p.sidebar.tree.items[heading].text(0))
        self.assertFalse(p.doc.dirty)
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_assist_shortcut_previews_instead_of_running_the_graph(self):
        p = self.page
        p.visit(studio.make_processor(self.home, "Edit"))
        p.assist_button.click()
        p.assist.input.setPlainText("Make the text clearer.")
        p.assist.input.setFocus()
        self.settle()
        with patch.object(p.bench, "run") as run, patch("gruve.post.models.ask") as ask:
            QTest.keyClick(p.assist.input, Qt.Key_Return, Qt.ControlModifier)
            self.settle()
            self.assertTrue(p.assist.reader.isVisible())
            run.assert_not_called()
            ask.assert_not_called()
            self.assertFalse(p.can_leave())
        self.assertTrue(p.editing())
        p.sidebar.api.click()
        p.reference.guide.click()
        self.settle()
        self.assertTrue(p.doc.readonly)
        self.assertIn("Write a GRUVE post-processor", p.source.code.text())

    def test_assist_keeps_manual_edits_made_before_review(self):
        import json
        p = self.page
        p.visit(studio.make_processor(self.home, "Edit"))
        a = p.assist
        p.assist_button.click()
        a.input.setPlainText("Shorten this function.")
        reply = json.dumps(dict(summary="Simplify.", files={"Edit/edit.py": "def process(v): return v\n"}))
        with patch("gruve.post.models.ask", return_value=reply):
            a.preview.click()
            a.reader.send.click()
            self.settle()
        new = "def process(v): return v.map(str.lower)\n"
        p.source.code.replace_all(new)
        a.review.click()
        a.reader.accept.click()
        self.assertTrue(a.reader.isVisible())
        self.assertIn("changed", a.reader.warning.text())
        self.assertEqual(p.source.doc.source, new)
        a.reader.reject.click()
        self.assertTrue(p.editing())
        self.assertTrue(p.sidebar.isEnabled())
        self.assertEqual(p.source.code.text(), new)

    def test_creator_names_files_without_leaving_fragments_or_resetting_the_previous_file(self):
        p = self.page
        before = p.doc
        previous = set(self.files.iterdir())
        p.sidebar.create.click()
        self.assertTrue(p.creating())
        p.creator.start.setCurrentIndex(p.creator.start.findData("score"))
        self.assertTrue(p.creator.location.text().endswith("presets/Decision score"))
        p.creator.name.setText("My custom name")
        p.creator.start.setCurrentIndex(p.creator.start.findData("blank"))
        self.assertTrue(p.creator.location.text().endswith("presets/My custom name"))
        p.creator.name.setText("../outside")
        self.assertFalse(p.creator.create.isEnabled())
        p.creator.name.setText("file.post")
        self.assertFalse(p.creator.create.isEnabled())
        p.creator.name.setText("Notes")
        self.assertTrue(p.creator.create.isEnabled())
        p.creator.cancel.click()
        self.assertFalse(p.creating())
        self.assertIs(p.doc, before)
        self.assertEqual(set(self.files.iterdir()), previous)
        p.make.click()
        self.assertEqual(p.creator.function.text(), "cleanup-haiku/10-cleanup.py")
        self.assertTrue(p.creator.start.isHidden())
        p.creator.name.setText("Copy")
        p.creator.create.click()
        self.assertEqual(p.doc.path, self.files/"Copy"/"main.post.py")
        self.assertIs(p.source.doc, before)
        self.assertFalse((self.files/"Copy.py").exists())
        self.assertEqual(self.home.preset(), "cleanup-haiku")

    def test_a_selection_with_no_single_entry_has_no_invented_graph(self):
        p = self.page
        folder = self.files / "several"
        folder.mkdir()
        for name in ("a.py", "b.py"):
            script = folder / name
            script.write_text("#!/usr/bin/env python3\ndef transform(text): return text.strip()\n")
            script.chmod(0o700)
        p.refresh()
        untouched = set(p.docs)
        p.open_processor("several")
        self.assertFalse(p.creating())
        self.assertEqual(set(p.docs), untouched)
        self.assertTrue(p.existing.isVisible())
        p.existing.click()
        self.settle()
        steps = self.shell.current
        self.assertEqual(steps.name, "several")
        steps.library_changed()
        self.shell.back()
        self.settle()
        self.assertTrue(p.existing.isVisible())
        self.assertEqual(p.step_name.text(), "several")

    def test_no_clipping_at_the_reported_window_size(self):
        p = self.copy("reading-card")
        # Qt can change pane sizes as the controls settle, without a splitter drag.
        p.workspace.setSizes([210, 160])
        self.settle()
        p.canvas.fit()
        p.workspace.setSizes([155, 215])
        self.settle()
        for key in (None, "headline", "card", ("card", 0)):
            if isinstance(key, str):
                p.file_action("browse", p.node_path(p.canvas.diagram.names[key]))
                self.assertEqual(p.canvas.selected_key(), key)
            else:
                p.diagram_action("pick", key)
            self.settle()
            self.assertLessEqual(p.inner.width(), p.viewport().width())
            self.assertLessEqual(p.inner.height(), p.viewport().height())
            self.assertGreater(p.canvas.width(), 500)
            self.assertGreaterEqual(p.canvas.height(), 112)
            for block in p.canvas.blocks.values():
                rect = p.canvas.mapFromScene(block.sceneBoundingRect()).boundingRect()
                self.assertTrue(p.canvas.viewport().rect().contains(rect), (key, rect))
            self.assertTrue(p.source.code.isVisible())
            self.assertGreater(p.source.code.height(), 100)
            self.assertGreater(p.bench.input.width(), 150)
