"""Exercise Studio with a real Python worker, a synthetic library and no model provider."""
import asyncio
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

try:
    from PySide6.QtCore import QEvent, QPoint, QPointF, QRect, Qt
    from PySide6.QtGui import QContextMenuEvent
    from PySide6.QtTest import QTest
    from PySide6.QtWidgets import QAbstractButton, QApplication, QLabel, QSplitterHandle
except ImportError:
    raise unittest.SkipTest("PySide6 is optional")

from ...nodes.test_redraw import COCONUT, GRAPH, LONG
from ...post import files as post_files
from ...post import author, catalog, migrate, studio, syntax
from ...post.catalog_fixture import LISTED, listed
from ...post.diagram import Wire
from ...service.pipeline import Home
from ...shape.filters import chain
from . import deep_links, graph_actions, graph_canvas, graph_menus, graph_new
from .graph_authoring import Conversation, Scope
from .graph_reference import ModelDialog, at_cursor, calls, definition
from .model_list import Lister
from .graph_studio import Studio
from .launcher_stand_in import Recorder
from .session import Session
from .test_menu import drag
from .ui import Shell

HERE = Path(__file__).parent


class Provider:
    """The model provider, and nothing more. Collecting, checking and saving run in `gruve.post.author`."""

    def __init__(self):
        self.sent, self.summary, self.files = [], "Nothing to change.", {}

    def reply(self, summary, files=None):
        """What the model answers next: a summary, and complete files by their name in the library."""
        self.summary, self.files = summary, dict(files or {})

    async def ask(self, model, payload, *, instructions):
        self.sent.append((model, json.loads(payload)))
        await asyncio.sleep(0)
        return json.dumps({"summary": self.summary, "files": self.files})


def titles(groups):
    return [[item.title for item in group if item] for group in groups if any(group)]


class Workspace(unittest.TestCase):
    size = QRect(0, 0, 1570, 986)
    use, insert = "Use for dictation", "Insert at cursor"

    @classmethod
    def setUpClass(cls):
        with patch.dict(os.environ, QT_QPA_PLATFORM="offscreen"):
            cls.app = QApplication.instance() or QApplication([])
        cls.app.setQuitOnLastWindowClosed(False)
        cls.entry = post_files.ENTRY

    def setUp(self):
        self.provider = Provider()
        self.enterContext(patch.object(author, "ask", self.provider.ask))
        # A model form neither reads a saved list nor asks a provider, unless a test arranges one.
        self.lists = listed(self, {})
        self.asking = patch.object(Lister, "ask", return_value=False)
        self.asked = self.asking.start()
        self.addCleanup(self.asking.stop)
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.home = Home(root / "config")
        self.home.ensure()
        self.files = self.home.presets
        self.graph = studio.make_processor(self.home, "journal").path
        self.folder = self.graph.parent
        self.home.select_preset("journal")
        self.session = Session(self.home, root / "run", root / "state" / "recording.json")
        self.session.state.parent.mkdir(exist_ok=True)
        self.session.state.write_text("{}")
        self.session.run = self.inline
        self.recorder = Recorder(self.session)
        self.shell = Shell(self.session)
        self.shell.screen_area = QRect(0, 0, 1920, 1080)
        from .script_editor import services
        services(self.shell).wants_vim = False
        self.enterContext(patch.object(Studio, "width_hint", self.size.width()))
        self.enterContext(patch.object(Studio, "height_hint", self.size.height()))
        self.shell.open(Studio)
        self.shell.show()
        self.page = self.shell.current
        self.page.confirm = lambda *_: True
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

    def settle(self, wait=0):
        if wait:
            QTest.qWait(wait)
        for _ in range(4):
            self.app.processEvents()
            self.app.sendPostedEvents(None, QEvent.DeferredDelete)

    def close(self):
        self.page.confirm = lambda *_: True
        self.shell.close()
        self.shell.deleteLater()
        self.settle()

    def named(self, *answers):
        replies = iter(answers)
        return patch("gruve.apps.controls.graph_actions.QInputDialog.getText",
                     side_effect=lambda *_, **__: (next(replies), True))

    def row(self, path):
        return self.page.sidebar.tree.items[path]

    def type(self, text):
        self.page.source.code.replace_all(text)
        self.settle()

    def said(self):
        return self.shell.footer.text()

    # What opens ----------------------------------------------------------------------------------

    def test_the_folder_in_use_opens_with_its_graph_its_files_as_tabs_and_one_header(self):
        p = self.page
        self.assertEqual(p.doc.path, self.graph)
        self.assertTrue(p.doc.graph)
        self.assertEqual(p.heading.toolTip(), str(self.graph))
        self.assertEqual(p.full_title, "journal")
        self.assertEqual([p.source.tabs.tabText(i).strip() for i in range(p.source.tabs.count())],
                         [self.entry, "edit.py"])
        self.assertEqual(self.row(self.folder).role, "processor")
        self.assertEqual(self.row(self.folder).badge, "in use")
        self.assertEqual(self.row(self.graph).role, "graph")
        self.assertIn("In use", p.use_button.text())
        self.assertFalse(p.use_button.isEnabled())
        self.assertEqual(p.save_button.text(), "Saved")
        self.assertFalse(p.save_button.isEnabled())
        self.assertTrue(p.view.isVisible())
        self.assertEqual(p.view.key, "both")
        self.assertTrue(p.canvas.isVisible() and p.source.isVisible() and p.inputs.isVisible())
        self.assertTrue(p.bench.isVisible())
        self.assertFalse(p.bench.showing())

    def test_every_kind_of_folder_says_what_it_is_and_the_tree_shows_which_one_is_open(self):
        """The shapes of a library that was converted from an older one."""
        p = self.page
        empty, loose, scripts = self.files / "cleanup-test", self.files / "unsorted", self.files / "cleanup-haiku"
        empty.mkdir()
        loose.mkdir()
        (loose / "haiku.py").write_text(studio.STARTER)
        (loose / "cleaner-system-prompt.md").write_text("Fix spelling.\n")
        p.refresh_from_disk()
        self.settle()
        bold = lambda: [path.name for path, item in p.sidebar.tree.items.items() if item.font(0).bold()]
        self.assertEqual(bold(), ["journal"])
        self.assertEqual(self.row(self.folder).badge, "in use")
        self.assertEqual(p.use_button.text().split()[-2:], ["In", "use"])
        # An empty folder does not answer a click with an error. It says what it is and what can be done.
        p.sidebar.activated(self.row(empty))
        self.settle()
        self.assertIs(p.book.currentWidget(), p.blank)
        self.assertEqual(p.blank_name.text(), "cleanup-test")
        self.assertIn("This folder is empty", p.blank_info.text())
        self.assertTrue(p.furnish.isVisible() and p.bin.isVisible())
        self.assertFalse(p.fresh.isVisible() or p.reopen.isVisible())
        self.assertEqual((p.sidebar.path(), bold()), (empty, ["cleanup-test"]))
        self.assertNotIn("no Python", self.said())
        # A folder of scripts names the file that dictation runs.
        p.sidebar.activated(self.row(scripts))
        self.settle()
        self.assertIs(p.book.currentWidget(), p.desk)
        self.assertEqual(p.remark.text(), "runs 10-cleanup.py, no graph")
        # The words that say what the folder is are read in full, also in the small window.
        self.assertTrue(p.remark.isVisible())
        self.assertGreaterEqual(p.remark.width(), p.remark.fontMetrics().horizontalAdvance(p.remark.text()))
        self.assertEqual(bold(), ["cleanup-haiku"])
        self.assertTrue(p.use_button.isVisible())
        # A folder of files that nothing runs says that, and offers no way to dictate with it.
        p.sidebar.activated(self.row(loose))
        self.settle()
        self.assertEqual(p.doc.path, loose / "haiku.py")
        self.assertEqual(p.remark.text(), "files only, nothing here runs for dictation")
        # The words that say what the folder is are read in full, also in the small window.
        self.assertTrue(p.remark.isVisible())
        self.assertGreaterEqual(p.remark.width(), p.remark.fontMetrics().horizontalAdvance(p.remark.text()))
        self.assertFalse(p.use_button.isVisible())
        self.assertEqual(bold(), ["unsorted"])
        self.assertEqual(p.sidebar.path(), loose / "haiku.py")  # The green row is the open file.
        # A right-click asks about a row and leaves the green one where it is.
        tree = p.sidebar.tree
        spot = tree.visualItemRect(self.row(scripts)).center()
        QTest.mousePress(tree.viewport(), Qt.RightButton, Qt.NoModifier, spot)
        QTest.mouseRelease(tree.viewport(), Qt.RightButton, Qt.NoModifier, spot)
        self.assertEqual(p.sidebar.path(), loose / "haiku.py")
        self.assertEqual([item.path for item in tree.selectedItems()], [loose / "haiku.py"])
        # The empty folder can be removed from where it explains itself.
        p.sidebar.activated(self.row(empty))
        self.settle()
        with patch.object(graph_actions, "desktop_trash", lambda path: path.rmdir()):  # No desktop in a test.
            p.bin.click()
            self.settle()
        self.assertFalse(empty.exists(), self.said())
        self.assertNotIn(empty, p.sidebar.tree.items)
        self.assertIs(p.book.currentWidget(), p.desk)  # Back at what was open before.

    def test_a_folder_of_scripts_opens_as_code_and_loose_files_have_their_own_group(self):
        p = self.page
        loose = self.files / "notes.py"
        loose.write_text(studio.STARTER)
        p.refresh_from_disk()
        self.settle()
        scripts = self.files / "cleanup-haiku"
        self.assertEqual(self.row(scripts).role, "folder")
        self.assertTrue(self.row(loose).loose)
        self.assertIsNotNone(p.sidebar.loose)
        self.assertEqual(p.sidebar.tidy.text(), "Sort into folders…")  # In full at both sizes.
        # The tree is flat: every top-level folder is a top-level row. Loose files are one group at the end,
        # and under it there is room to right-click the library itself.
        top = [p.sidebar.tree.topLevelItem(i) for i in range(p.sidebar.tree.topLevelItemCount())]
        self.assertEqual([item.role for item in top][-2:], ["group", "space"])
        self.assertTrue(all(item.path.parent == self.files for item in top if item.path))
        self.assertIs(self.row(loose).parent(), p.sidebar.loose)
        self.assertTrue(p.sidebar.loose.isExpanded())
        p.open_path(scripts)
        self.settle()
        self.assertEqual(p.doc.path, scripts / "10-cleanup.py")
        self.assertFalse(p.view.isVisible())
        self.assertFalse(p.page.isVisible())
        self.assertTrue(p.source.isVisible())
        self.assertEqual(p.full_title, "cleanup-haiku")
        self.assertEqual(p.use_button.text(), self.use)
        self.assertTrue(p.use_button.isEnabled())
        self.assertFalse(p.sidebar.node.isEnabled())
        p.use_button.click()
        self.settle()
        self.assertEqual(self.home.preset(), "cleanup-haiku")
        self.assertEqual(self.row(scripts).badge, "in use")
        self.assertEqual(self.row(self.folder).badge, "")
        self.assertIn("runs 10-cleanup.py", p.remark.text())
        self.assertFalse(p.bench.scope.isVisible())
        place = p.use_button.mapTo(p, QPoint(0, 0))
        p.open_path(loose)
        self.settle()
        self.assertEqual(p.full_title, "notes.py")
        self.assertFalse(p.view.isVisible())
        self.assertIn("loose", p.remark.text())
        # The header keeps its slots, so what is left of them does not jump from one folder to the next.
        p.open_path(self.folder)
        self.settle()
        self.assertEqual(p.use_button.mapTo(p, QPoint(0, 0)), place)
        self.assertEqual(p.remark.text(), "")

    def test_tabs_tree_and_nodes_select_each_other_and_the_inspector_follows(self):
        p = self.page
        code = self.folder / "edit.py"
        p.canvas.scene().clearSelection()
        self.settle()
        self.assertIn("Nothing selected", p.inputs.detail.text())
        self.assertFalse(p.inputs.rule.isVisible())
        p.diagram_action("pick", "edit")
        self.settle()
        self.assertEqual(p.source.doc.path, code)
        self.assertEqual(p.sidebar.tree.currentItem().path, code)
        self.assertEqual(p.inputs.title.text(), "edit")
        self.assertTrue(p.inputs.rule.isVisible() and p.inputs.out.isVisible() and p.inputs.trial.isVisible())
        self.assertEqual(p.doc.path, self.graph)
        p.source.tabs.setCurrentIndex(0)
        self.settle()
        self.assertEqual(p.source.doc.path, self.graph)
        p.sidebar.clicked(self.row(code), 0)
        self.settle()
        self.assertEqual(p.source.doc.path, code)
        self.assertEqual(p.canvas.selected_key(), "edit")
        p.diagram_action("pick", "said")
        self.settle()
        self.assertEqual(p.inputs.title.text(), "Transcript")
        self.assertFalse(p.inputs.rule.isVisible() or p.inputs.out.isVisible() or p.inputs.trial.isVisible())

    def test_view_switch_shows_graph_code_or_both_in_one_vertical_stack(self):
        p = self.page
        p.view.pick("code")
        self.settle()
        self.assertFalse(p.page.isVisible())
        self.assertTrue(p.source.isVisible() and p.bench.isVisible())
        p.view.pick("graph")
        self.settle()
        self.assertTrue(p.canvas.isVisible() and p.inputs.isVisible() and p.bench.isVisible())
        self.assertFalse(p.source.isVisible())
        p.view.pick("both")
        self.settle()
        self.assertEqual(p.vertical.orientation(), Qt.Vertical)
        self.assertLess(p.canvas.mapTo(p, QPoint(0, 0)).y(), p.source.mapTo(p, QPoint(0, 0)).y())
        self.assertLess(p.source.mapTo(p, QPoint(0, 0)).y(), p.bench.mapTo(p, QPoint(0, 0)).y())
        self.assertEqual(p.inputs.height(), 38)

    # The canvas ----------------------------------------------------------------------------------

    def test_zooming_keeps_the_place_under_the_mouse(self):
        from .test_visual import zooms_in_place
        self.page.view.pick("graph")
        self.settle()
        zooms_in_place(self, self.page.canvas)

    def test_selection_never_moves_nodes_or_changes_zoom(self):
        p = self.page
        p.view.pick("graph")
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
                point = v.mapFromScene(block.mapToScene(QPointF(67, 30)))
                for button in (Qt.LeftButton, Qt.RightButton):
                    with patch.object(graph_menus, "show") as menu:
                        QTest.mousePress(v.viewport(), button, pos=point)
                        self.settle()
                        QTest.mouseMove(v.viewport(), point + QPoint(1, 1))
                        QTest.mouseRelease(v.viewport(), button, pos=point + QPoint(1, 1))
                        if button == Qt.RightButton:
                            self.app.sendEvent(v.viewport(), QContextMenuEvent(
                                QContextMenuEvent.Mouse, point, v.viewport().mapToGlobal(point)))
                        self.settle()
                    self.assertEqual(menu.called, button == Qt.RightButton, name)
                    self.assertEqual(v.selected_key(), name)
                    self.assertEqual(before, v.positions(), name)
                    self.assertEqual(view, v.viewportTransform(), name)
                    self.assertFalse(p.layout_path(p.doc).exists())
        v.fit()
        self.settle()
        self.assertGreater(v.transform().m11(), view.m11())
        for block in v.blocks.values():
            self.assertTrue(v.viewport().rect().contains(v.mapFromScene(block.sceneBoundingRect()).boundingRect()))

    def test_drag_moves_a_node_and_a_drag_between_dots_adds_a_wire(self):
        p = self.page
        other = self.folder / "count.py"
        other.write_text(studio.STARTER)
        p.refresh_from_disk()
        p.attach(other, where="free", point=QPointF(0, 220))
        self.settle()
        v = p.canvas
        v.fit()
        self.settle()
        block = v.blocks["count"]
        self.assertFalse(p.canvas.diagram.names["count"].wires)
        scale = v.transform().m11()
        start = v.mapFromScene(block.mapToScene(QPointF(70, 30)))
        end = start + QPoint(-24, 18)
        before, source = block.pos(), p.doc.source
        QTest.mousePress(v.viewport(), Qt.LeftButton, pos=start)
        QTest.mouseMove(v.viewport(), end)
        QTest.mouseRelease(v.viewport(), Qt.LeftButton, pos=end)
        self.settle()
        self.assertNotEqual(before, block.pos())
        self.assertEqual(source, p.doc.source)
        self.assertEqual(scale, v.transform().m11())
        origin = v.blocks["said"]
        start = v.mapFromScene(origin.mapToScene(origin.output()))
        end = v.mapFromScene(block.mapToScene(block.input()))
        QTest.mousePress(v.viewport(), Qt.LeftButton, pos=start)
        QTest.mouseMove(v.viewport(), end)
        QTest.mouseRelease(v.viewport(), Qt.LeftButton, pos=end)
        self.settle()
        self.assertEqual(syntax.read(p.doc.source).diagram.names["count"].wires, (Wire("said"),))
        p.diagram_action("connect", ("count", "count"))
        self.assertTrue(self.said())

    def test_the_graph_the_code_and_the_handles_keep_their_drags(self):
        p = self.page
        p.canvas.fit()
        self.settle()
        canvas = p.canvas.viewport().mapTo(self.shell, QPoint(0, 0))
        block = p.canvas.blocks["edit"]
        node = canvas + p.canvas.mapFromScene(block.mapToScene(QPointF(70, 30)))
        was = block.pos()
        self.assertEqual(drag(self.shell, node), QPoint())
        self.assertNotEqual(block.pos(), was)
        code = p.source.code.surface
        for start in (canvas + QPoint(6, 6), code.viewport(), p.sidebar.tree.viewport(), p.source.tabs,
                      *(handle for handle in self.shell.findChildren(QSplitterHandle) if handle.isVisible())):
            with self.subTest(start=start):
                self.assertEqual(drag(self.shell, start), QPoint())
        self.assertNotEqual(drag(self.shell, self.shell.title), QPoint())

    def test_a_pane_that_changes_width_shows_the_whole_graph_again(self):
        p = self.page
        v = p.canvas

        def whole():
            return all(v.viewport().rect().contains(v.mapFromScene(block.sceneBoundingRect()).boundingRect())
                       for block in v.blocks.values())
        self.assertTrue(whole())
        for width in (330, 520):  # A splitter drag, to a narrow pane and back to a wider one.
            p.side.setSizes([p.side.width() - width, width])
            self.settle()
            self.assertTrue(whole(), width)
            self.assertLessEqual(v.transform().m11(), 1)
        p.sidebar.tab("chat")  # A tab switch that halves the pane.
        self.settle(20)
        self.assertTrue(whole())
        # However small the graph is drawn, a node's name stays large enough to read.
        scale = v.transform().m11()
        self.assertGreaterEqual(max(13 * min(1.25, max(1, 1 / scale)), graph_canvas.LEGIBLE / scale) * scale,
                                graph_canvas.LEGIBLE - .5)

    # Adding and copying --------------------------------------------------------------------------

    def test_a_new_node_starts_unconnected_and_duplicate_makes_a_copy_beside_it(self):
        p = self.page
        with self.named("count.py"):
            p.new_file("function", where="free", point=QPointF(40, 200))
        self.settle()
        count = self.folder / "count.py"
        self.assertTrue(count.is_file())
        diagram = syntax.read(p.doc.source).diagram
        self.assertEqual(diagram.names["count"].wires, ())
        self.assertTrue(p.doc.dirty)
        # The file exists at once. The graph stays a draft until the node has an input.
        p.save()
        self.settle()
        self.assertIn("Connect an input to count", self.said())
        p.diagram_action("connect", ("said", "count"))
        p.save()
        self.settle()
        self.assertFalse(p.doc.dirty, self.said())
        p.diagram_action("duplicate", "edit")
        self.settle()
        copy = self.folder / "edit-copy.py"
        self.assertEqual(copy.read_text(), (self.folder / "edit.py").read_text())
        made = syntax.read(p.doc.source).diagram.names["edit_copy"]
        self.assertEqual((made.path, made.wires), ("edit-copy.py", ()))
        original, beside = p.canvas.blocks["edit"], p.canvas.blocks["edit_copy"]
        self.assertGreater(beside.y(), original.y())
        self.assertLess(abs(beside.x() - original.x()), 80)

    def test_a_file_from_another_folder_is_copied_into_this_one_before_it_becomes_a_node(self):
        p = self.page
        other = studio.make_processor(self.home, "terminal", source=studio.NEW_FUNCTION).path.parent
        p.refresh_from_disk()
        groups = graph_menus.node_list(p, where="after", origin="edit")
        copy = groups[1][0]
        self.assertEqual(copy.title, "Copy from another post-processor")
        folder, = [item for item in copy.sub[0] if item.title == "terminal"]
        take, = [item for item in folder.sub[0] if item.title == "edit.py"]
        take.run()
        self.settle()
        made = self.folder / "edit-2.py"
        self.assertEqual(made.read_text(), (other / "edit.py").read_text())
        node = syntax.read(p.doc.source).diagram.names["edit_2"]
        self.assertEqual((node.path, node.wires), ("edit-2.py", (Wire("edit"),)))
        self.assertEqual((other / "edit.py").read_text(), studio.NEW_FUNCTION)

    # Saving --------------------------------------------------------------------------------------

    def test_save_writes_every_changed_file_of_the_folder_and_the_header_counts_them(self):
        p = self.page
        code = self.folder / "edit.py"
        p.open_path(code)
        self.settle()
        self.type("def process(value) -> Transcript:\n    return value.map(str.upper)\n")
        self.assertIn("1 unsaved" if p.top.width() >= 820 else " 1", p.tag.text())
        self.assertIn("1 unsaved", p.tag.toolTip())
        self.assertEqual(p.save_button.text(), "Save")
        self.assertTrue(p.save_button.isEnabled())
        self.assertFalse(p.use_button.isEnabled())
        p.refresh()
        self.assertTrue(self.row(code).unsaved and self.row(self.folder).unsaved)
        self.assertEqual(self.row(self.folder).badge, "in use")
        index = p.source_paths.index(code)
        self.assertTrue(p.source.unsaved(index))
        self.assertEqual(p.source.tabs.tabText(index), "edit.py")
        p.diagram_action("pick", "deliver")
        p.inputs.out.click()
        self.settle()
        self.assertIn("2 unsaved", p.tag.toolTip())
        self.assertEqual(code.read_text(), studio.STARTER)
        p.save_button.click()
        self.settle()
        self.assertIn("upper", code.read_text())
        self.assertEqual(self.graph.read_text(), p.doc.source)
        self.assertEqual(p.save_button.text(), "Saved")
        self.assertEqual(p.tag.text(), "")
        self.assertFalse(self.row(code).unsaved)
        self.assertFalse(p.source.unsaved(p.source_paths.index(code)))

    def test_a_changed_file_does_not_overwrite_the_outside_edit(self):
        p = self.page
        p.diagram_action("pick", "deliver")
        p.inputs.out.click()
        self.settle()
        self.assertTrue(p.doc.dirty)
        self.graph.write_text("# Out of date")
        p.save_button.click()
        self.settle()
        self.assertIn("changed on disk", self.said())
        self.assertEqual(self.graph.read_text(), "# Out of date")
        self.assertTrue(p.doc.dirty)
        self.assertFalse(p.busy)

    def test_changes_made_on_disk_by_something_else_appear_and_never_replace_a_draft(self):
        p = self.page
        code = self.folder / "edit.py"
        p.open_path(code)
        self.settle()
        changed = "def process(v) -> Transcript: return v.map(str.upper)\n"
        code.write_text(changed)
        made = studio.make_processor(self.home, "by-voice").path.parent
        p.disk_changed()
        self.settle()
        self.assertEqual(self.row(made).role, "processor")
        self.assertEqual(p.source.code.text(), changed)
        draft = changed.replace("upper", "title")
        self.type(draft)
        code.write_text(studio.STARTER)
        (made / "extra.md").write_text("more")
        p.disk_changed()
        self.settle()
        self.assertEqual(p.source.code.text(), draft)
        self.assertIn(made / "extra.md", p.sidebar.tree.items)
        self.assertIn(str(made), p.watch.directories())
        p.save()
        self.settle()
        self.assertEqual(code.read_text(), studio.STARTER)
        self.assertIn("changed on disk", self.said())

    def test_test_bar_runs_the_draft_and_the_drawer_shows_one_node_or_the_whole_graph(self):
        p = self.page
        code = self.folder / "edit.py"
        p.open_path(code)
        self.type("def process(value) -> Transcript:\n    return value.map(str.upper)\n")
        self.assertIn("ever pasted", p.bench.input.placeholderText())
        p.bench.load("quiet words")
        self.assertEqual(p.bench.scope.currentData(), "graph")
        v = p.canvas

        def places():
            """Where the graph, its nodes and the inspector are on the page."""
            return ([v.viewport().mapTo(p, v.mapFromScene(block.scenePos())) for block in v.blocks.values()],
                    v.transform().m11(), p.inputs.mapTo(p, QPoint(0, 0)), p.source.tabs.mapTo(p, QPoint(0, 0)))
        before, code_height = places(), p.source.height()
        p.bench.go.click()
        self.settle()
        self.assertTrue(p.bench.showing(), self.said())
        self.assertEqual(p.bench.output.toPlainText(), "QUIET WORDS")
        said = p.bench.status.text()  # What ran, what dictation would do with it, and that nothing was pasted.
        self.assertGreaterEqual(p.bench.status.width(), p.bench.status.fontMetrics().horizontalAdvance(said))
        self.assertTrue(said.startswith("Whole graph  ·  would paste 1 result"), said)
        self.assertIn("nothing was pasted", said)
        self.assertEqual(code.read_text(), studio.STARTER)
        self.assertFalse(self.recorder.sent)
        # The drawer took its height from the code. Nothing above the code moved or changed size.
        self.assertEqual(places(), before)
        self.assertEqual(p.source.height(), code_height - p.bench.drawer.height())
        p.bench.shut.click()
        self.settle()
        self.assertFalse(p.bench.showing())
        self.assertEqual((places(), p.source.height()), (before, code_height))
        # Testing one node is a single run. What Run test means stays as it was set.
        p.diagram_action("trial", "edit")
        self.settle()
        self.assertEqual(p.bench.scope.currentData(), "graph")
        self.assertEqual(p.bench.output.toPlainText(), "QUIET WORDS")
        self.assertTrue(p.bench.status.text().startswith("edit only  ·  returned 1 result"), p.bench.status.text())
        self.assertNotIn("no paste", p.bench.status.text())
        self.assertEqual(self.home.preset(), "journal")
        # With the code hidden the drawer covers the foot of the canvas, and the graph is not drawn again.
        p.bench.shut.click()
        p.view.pick("graph")
        self.settle()
        still = places()[:3]  # In Graph view the inspector and its Test button stay put as well.
        bar = p.bench.go.mapTo(p, QPoint(0, 0))
        p.bench.go.click()
        self.settle()
        self.assertTrue(p.bench.showing())
        self.assertEqual(places()[:3], still)
        self.assertEqual(p.bench.go.mapTo(p, QPoint(0, 0)), bar)
        self.assertLess(p.bench.drawer.mapTo(p, QPoint(0, 0)).y(), p.inputs.mapTo(p, QPoint(0, 0)).y())
        p.view.pick("both")
        self.settle()
        self.assertTrue(p.bench.showing())
        self.assertGreater(p.bench.drawer.mapTo(p, QPoint(0, 0)).y(), p.source.mapTo(p, QPoint(0, 0)).y())

    # Creating ------------------------------------------------------------------------------------

    def test_new_sheet_names_what_it_creates_and_enter_creates_and_opens_it(self):
        p = self.page
        p.sidebar.create.click()
        self.settle()
        sheet = p.creator
        self.assertTrue(p.creating())
        self.assertTrue(sheet.name.hasFocus())
        self.assertEqual(sheet.start(), "visual")  # Dragging nodes comes first. Code is there for who wants it.
        self.assertEqual(sheet.creates[:2], ["presets/untitled/", "main.graph.coco"])
        sheet.options["blank"].radio.setChecked(True)
        self.settle()
        self.assertEqual(sheet.creates[:2], ["presets/untitled/", self.entry])
        # Every start says what it makes at both sizes, and Chat is one link away, beside the buttons.
        self.assertTrue(all(option.detail.isVisible() for option in sheet.options.values()))
        self.assertTrue(sheet.hint.isVisible())
        self.assertEqual(sheet.hint.y(), sheet.cancel.y() + (sheet.cancel.height() - sheet.hint.height()) // 2)
        if p.small():  # Without room for the Creates box, a full line above the buttons says the same.
            self.assertTrue(sheet.brief.isVisible() and sheet.brief.text().startswith("Creates untitled/"))
            self.assertLess(sheet.brief.geometry().bottom(), sheet.cancel.y())
            self.assertGreater(sheet.brief.width(), sheet.width() - 60)
        with patch.object(p, "describe_in_chat") as chat:
            p.sidebar.nothing.linkActivated.emit("chat")
        self.assertTrue(chat.called)
        # With an empty library the pane says where to type, and its link opens Chat.
        self.assertIn("Name your first one on the right", p.sidebar.nothing.text())
        sheet.name.setText("journal")
        self.assertFalse(sheet.create.isEnabled())
        sheet.options["model"].radio.setChecked(True)
        self.settle()
        sheet.name.setText("polish")
        self.assertEqual(sheet.creates[0], "presets/polish/")
        self.assertTrue(any(name.endswith(".md") for name in sheet.creates))
        self.assertTrue(sheet.create.isEnabled())
        QTest.keyClick(sheet.name, Qt.Key_Return)
        self.settle()
        made = self.files / "polish"
        self.assertEqual(p.doc.path, made / self.entry)
        self.assertEqual(sorted(path.name for path in made.iterdir()), sorted(sheet.creates[1:]))
        self.assertFalse(p.creating())
        self.assertEqual(self.home.preset(), "journal")
        self.assertEqual(p.use_button.text(), self.use)
        self.assertTrue(p.use_button.isEnabled())

    def test_a_new_graph_of_nodes_opens_on_its_canvas_with_a_nodes_tab(self):
        p = self.page
        p.sidebar.create.click()
        self.settle()
        p.creator.name.setText("drawn")
        QTest.keyClick(p.creator.name, Qt.Key_Return)
        self.settle()
        self.assertTrue(p.drawing_open())
        self.assertEqual({path.name for path in (self.files / "drawn").iterdir() if path.suffix != ".json"}, {"main.graph.coco", "main.graph.py"})
        self.assertEqual(p.sidebar.current(), "nodes")
        self.assertFalse(p.sidebar.tabs.buttons["nodes"].isHidden())
        self.assertIn("Space  Find a node", p.hint)
        self.assertEqual(p.visual.graph.boxes, ())
        self.assertEqual(self.home.preset(), "journal")  # Looking at a graph does not use it.
        (self.files / "drawn/system.md").write_text("Be brief.")
        p.refresh()
        with patch.object(p, "popup") as popup:  # Chat may change the prompt, and not the file that the drawing writes.
            p.chat.add_menu()
        folder = next(item for item in popup.call_args.args[0][0] if item.title.endswith("drawn"))
        self.assertEqual([item.title for group in folder.sub for item in group], ["system.md"])
        p.sidebar.tab("files")
        p.sidebar.create.click()
        self.settle()
        p.creator.name.setText("second")
        QTest.keyClick(p.creator.name, Qt.Key_Return)
        self.settle()
        self.assertEqual((p.visual.doc.title, p.sidebar.current()), ("second", "nodes"))
        p.open_path(self.files / "drawn")
        self.settle()
        self.assertEqual(p.visual.doc.title, "drawn")
        p.visual.add("paste")
        self.assertTrue(p.visual.unsaved())
        p.visual.save()
        self.assertFalse(p.visual.unsaved())
        p.open_path(self.files / "journal")  # Python opens as before, and the tab goes away with the canvas.
        self.settle()
        self.assertFalse(p.drawing_open())
        self.assertTrue(p.sidebar.tabs.buttons["nodes"].isHidden())
        self.assertEqual(p.sidebar.current(), "files")

    @COCONUT
    def test_a_python_cleaner_opens_as_nodes_with_one_button(self):
        p, folder = self.page, self.files / "cleanup"
        self.assertNotEqual(p.offer.text(), "Open as nodes")  # This one does something else.
        folder.mkdir()
        for file, text in (("main.graph.py", GRAPH), ("clean.py", LONG), ("rules.md", "Tidy up.")):
            (folder / file).write_text(text)
        p.refresh()
        p.open_processor("cleanup")
        self.settle()
        self.assertFalse(p.drawing_open())
        self.assertEqual((p.offer.text(), p.offer.isVisible()), ("Open as nodes", True))
        p.offer.click()
        self.settle()
        self.assertTrue(p.drawing_open())
        self.assertEqual({box.type for box in p.visual.graph.boxes}, {"strip", "wrap_tag", "endpoint", "load_file", "ask", "strip_tag", "paste"})
        self.assertFalse(p.visual.typing.problems)
        self.assertFalse((folder / "clean.py").exists())
        self.assertEqual(next(self.files.glob(".before-conversion/*/cleanup/clean.py")).read_text(), LONG)

    def test_clone_asks_only_for_a_name_and_copies_a_folder_or_a_loose_script(self):
        p = self.page
        asked = []

        def answer(code, name=None):
            def show(dialog):
                asked.append((dialog.windowTitle(), dialog.name.text(), dialog.go.isEnabled(), dialog.message.text()))
                if name:
                    dialog.name.setText(name)
                return code
            return patch.object(graph_new.Clone, "exec", show)

        p.sidebar.tree.setCurrentItem(self.row(self.folder))
        with answer(0):
            p.tree_key("copy")
        self.settle()
        self.assertEqual(asked[-1][:3], ("GRUVE · Clone journal", "journal-copy", True))
        self.assertIn("presets/journal-copy/", asked[-1][3])
        self.assertFalse(p.creating())
        self.assertFalse((self.files / "journal-copy").exists())
        self.assertEqual(p.doc.path, self.graph)
        with answer(1):
            p.clone(self.folder)
        self.settle()
        copy = self.files / "journal-copy"
        self.assertEqual(p.doc.path, copy / self.entry, self.said())
        self.assertEqual((copy / "edit.py").read_text(), (self.folder / "edit.py").read_text())
        self.assertEqual(self.home.preset(), "journal")
        with answer(1, "journal"):  # A name that is taken cannot be confirmed.
            p.clone(self.folder)
        self.settle()
        self.assertEqual(len([path for path in self.files.iterdir() if path.name.startswith("journal")]), 2)
        loose = self.files / "notes.py"
        loose.write_text(studio.STARTER)
        loose.chmod(0o700)
        p.refresh_from_disk()
        offer = next(item for item in self.flat(graph_menus.tree(p, [self.row(loose)]))
                     if item.title == "Make a post-processor…")
        with answer(1):
            offer.run()
        self.settle()
        made = self.files / "notes-copy"
        self.assertTrue((made / self.entry).is_file(), self.said())
        self.assertEqual(p.doc.path, made / self.entry)
        self.assertTrue(loose.is_file())

    def test_tidy_up_previews_the_plan_and_moves_nothing_until_confirmed(self):
        p = self.page
        loose = self.files / "notes.py"
        loose.write_text(studio.STARTER)
        p.refresh_from_disk()
        self.settle()
        self.assertTrue(self.row(loose).loose)
        dialogs = []

        def answer(code):
            def show(dialog):
                dialogs.append((dialog.rows, dialog.apply.text(), dialog.apply.isEnabled(),
                                dialog.heading.text()))
                return code
            return patch.object(graph_new.Tidy, "exec", show)

        with answer(0):
            p.sidebar.tidy.click()
        self.settle()
        rows, button, enabled, heading = dialogs[-1]
        # One row in three columns: the file, where it goes, and why. The title says the same in words.
        self.assertEqual([row[:2] for row in rows], [["notes.py", "→  unsorted/notes.py"]])
        self.assertEqual(heading, "Move 1 loose file to unsorted/")
        self.assertEqual((button, enabled), ("Move 1 file", True))
        self.assertTrue(loose.is_file())
        # A draft that is not saved yet is not on disk, so it survives the move and stays open.
        chat = p.chat
        p.sidebar.tab("chat")
        chat.may.setCurrentIndex(chat.may.findData("new"))
        chat.may.activated.emit(chat.may.currentIndex())
        new = self.files / "terse"
        self.provider.reply("A new one.", {f"terse/{self.entry}": self.graph.read_text(),
                                           "terse/edit.py": studio.NEW_FUNCTION})
        self.ask("Make terse").take.click()
        self.settle()
        p.sidebar.tab("files")
        with answer(1):
            p.sidebar.tidy.click()
        self.settle()
        self.assertFalse(loose.exists(), self.said())
        self.assertEqual((self.files / "unsorted" / "notes.py").read_text(), studio.STARTER)
        self.assertIn("Moved 1 file", self.said())
        self.assertIsNone(p.sidebar.loose)
        self.assertIsNone(p.sidebar.tidy)
        self.assertTrue(p.docs[new / self.entry].pending)
        self.assertEqual(p.doc.path, new / self.entry)
        self.assertEqual(self.row(new).role, "processor")

    def test_tidy_up_shows_what_cannot_move_and_will_not_start_until_it_is_sorted_out(self):
        p = self.page
        old = self.files / ("journal" + migrate.OLD)  # An earlier graph whose folder already has one.
        old.write_text(self.graph.read_text())
        loose = self.files / "notes.py"
        loose.write_text(studio.STARTER)
        p.refresh_from_disk()
        seen = []

        def show(dialog):
            seen.append((dialog.apply.isEnabled(), dialog.rows[0][2], dialog.warning.text()))
            return 1  # Even if the dialog were accepted, a plan with a conflict is never applied.
        with patch.object(graph_new.Tidy, "exec", show):
            p.sidebar.tidy.click()
        self.settle()
        (enabled, first, warning), = seen
        self.assertFalse(enabled)
        self.assertEqual(first, "cannot move")
        self.assertEqual(warning, f"journal{migrate.OLD} cannot move. A graph with this name already exists "
                                  "in journal/.\nNothing moves until it can. Rename it or move it in your "
                                  "file manager, then sort again.")
        self.assertTrue(old.is_file() and loose.is_file())
        # An edit to a saved file would be moved or relinked under its own draft, so it also waits.
        old.unlink()
        p.open_path(self.folder / "edit.py")
        self.type("def process(value) -> Transcript:\n    return value\n")
        seen.clear()
        with patch.object(graph_new.Tidy, "exec", show):
            p.sidebar.tidy.click()
        self.settle()
        self.assertFalse(seen[0][0])
        self.assertIn("edit.py", seen[0][2])
        self.assertTrue(loose.is_file())

    # Menus ---------------------------------------------------------------------------------------

    def flat(self, groups):
        for group in groups:
            for item in group:
                if item:
                    yield item

    def test_every_menu_keeps_one_group_order_with_remove_last_and_names_under_a_title(self):
        p = self.page
        loose = self.files / "notes.py"
        loose.write_text(studio.STARTER)
        studio.make_processor(self.home, "terminal")
        p.refresh_from_disk()
        self.settle()
        code = self.folder / "edit.py"
        menus = {
            "blank": graph_menus.canvas(p, None, QPointF(0, 0)),
            "node": graph_menus.canvas(p, "edit", None),
            "transcript": graph_menus.canvas(p, "said", None),
            "paste": graph_menus.canvas(p, "deliver", None),
            "wire": graph_menus.canvas(p, ("edit", 0), None),
            "folder": graph_menus.tree(p, [self.row(self.folder)]),
            "file": graph_menus.tree(p, [self.row(code)]),
            "loose": graph_menus.tree(p, [self.row(loose)]),
            "several": graph_menus.tree(p, [self.row(code), self.row(loose)]),
            "empty": graph_menus.tree(p, []),
            "tab": graph_menus.tab(p, code),
            "add": graph_menus.node_list(p, where="free", point=QPointF(0, 0)),
        }
        menus["graph"] = graph_menus.tree(p, [self.row(self.graph)])
        menus["heading"] = graph_menus.tree(p, "loose")
        # Every menu starts with what was clicked, as it is written.
        self.assertEqual(titles(menus["blank"]), [["Graph of journal"], ["Add node here"],
                                                  ["Zoom to fit", "Tidy layout"]])
        self.assertEqual(titles(menus["node"]), [
            ["edit"], ["Open code", "Test this node", "Chat about this node", "Find uses"],
            ["Insert after", "Add branch", "Connect from"], ["Return this result"],
            ["Rename…", "Duplicate"], ["Remove from graph"]])
        self.assertEqual(titles(menus["transcript"]), [["Transcript"], ["Insert after", "Add branch"]])
        self.assertEqual(titles(menus["paste"])[:3], [["Paste"], ["Insert before", "Add branch", "Connect from"],
                                                      ["Return this result"]])
        self.assertEqual(titles(menus["wire"]), [["Transcript → edit"], ["Insert node on wire"],
                                                 ["Output port…", "Input order…"], ["Disconnect"]])
        self.assertEqual(titles(menus["folder"]), [
            ["journal/"], ["Open", "In use for dictation", "Chat about this folder"], ["New in this folder"],
            ["Rename…", "Clone…"], ["Move to Trash"]])
        self.assertEqual(titles(menus["file"]), [
            ["edit.py"], ["Open", "Test this file", "Chat about this file", "Find uses"], ["Add to graph again"],
            ["Rename…", "Duplicate"], ["Move to Trash"]])
        # The graph file keeps its name and its place. Only the folder is renamed, cloned or removed.
        self.assertEqual(titles(menus["graph"]), [[self.entry],
                                                  ["Open", "Test this graph", "Chat about this file", "Find uses"]])
        # A tab offers what its file offers in Files, and the way to find it there.
        self.assertEqual(titles(menus["tab"]), [["edit.py"], ["Test this file", "Chat about this file", "Find uses"],
                                                ["Reveal in Files"]])
        self.assertEqual({item.key for name in ("folder", "file", "graph", "loose") for item in menus[name][1]
                          if item.title == "Open"}, {"Enter"})
        self.assertEqual(titles(menus["loose"])[1:3], [
            ["Open", "Test this file", "Chat about this file", "Find uses"],
            ["Make a post-processor…", "Move into"]])
        self.assertEqual(titles(menus["several"]), [["2 items"], ["Chat about 2 items"], ["Move 2 items to Trash"]])
        self.assertEqual(titles(menus["empty"]), [["Library"], ["New post-processor…"], ["Refresh from disk"]])
        self.assertEqual(titles(menus["heading"]), [["Loose files"], ["Sort into folders…"], ["Refresh from disk"]])
        self.assertEqual(titles(menus["add"])[:2], [
            ["New Python function…", "New model call…", "New decision score…"],
            ["Copy from another post-processor", "Add a loose file"]])
        # A menu that adds a node says where the node will land before a kind is chosen.
        landing = lambda **where: graph_menus.node_list(p, heading=True, **where)[0][0].title
        self.assertEqual(landing(where="after", origin="edit"), "Add after edit")
        self.assertEqual(landing(where="after", origin="deliver"), "Add before Paste")
        self.assertEqual(landing(where="after", origin=("edit", 0)), "Add on this wire")
        self.assertEqual(landing(where="branch", origin="said"), "Add as a branch of Transcript")
        self.assertEqual(landing(where="free", point=QPointF(0, 0)), "Add to journal, unconnected")
        # An edit adds the one way to drop it, between the names and the Trash.
        p.open_path(code)
        self.type("def process(value) -> Transcript:\n    return value\n")
        p.refresh()
        self.assertEqual(titles(graph_menus.tree(p, [self.row(code)]))[-2:],
                         [["Discard unsaved changes…"], ["Move to Trash"]])
        self.assertEqual(titles(graph_menus.tree(p, [self.row(self.folder)]))[-2:],
                         [["Discard unsaved changes…"], ["Move to Trash"]])
        p.discard_changes(self.folder)
        self.settle()
        self.assertFalse(any(doc.dirty for doc in p.docs.values()))
        self.assertEqual(p.source.code.text(), studio.STARTER)
        names = {entry.path.name for entry in p.items} | {entry.path.parent.name for entry in p.items}
        for name, groups in menus.items():
            top = [item for item in self.flat(groups) if not item.name]
            dangers = [item for item in top if item.danger]
            self.assertLessEqual(len(dangers), 1, name)
            if dangers:
                self.assertIs(top[-1], dangers[0], name)
            # A name of a file or folder never sits at the top level. Its submenu's title says what it does.
            self.assertFalse([item.title for item in top if item.title in names], name)
            for item in top:
                self.assertNotIn(item.title, ("Assist", "Reference", "Apply", "New folder", "Move to…",
                                              "Revert to saved", "Continue after"), name)
        old = ("Edit function", "Run just this file", "Show uses", "Rename binding", "Limit graph",
               "Generate text", "Score a decision", "Fit graph", "Arrange nodes", "Inspect wire from")
        every = [item.title for groups in menus.values() for item in self.flat(groups)]
        self.assertFalse([title for title in every if title.startswith(old)])

    def test_a_menu_and_its_submenu_open_inside_the_window_at_any_edge(self):
        p = self.page
        studio.make_processor(self.home, "a-rather-long-post-processor-name-for-meeting-notes")
        p.refresh_from_disk()
        self.settle()
        frame = graph_menus.frame_of(p)
        for corner in (frame.bottomRight(), frame.topRight(), frame.bottomLeft()):
            menu = graph_menus.show(p, graph_menus.canvas(p, "edit", None), corner)
            self.settle(40)
            self.assertTrue(frame.contains(menu.geometry()), (corner, menu.geometry()))
            child = next(action.menu() for action in menu.actions() if action.text() == "Insert after")
            self.assertEqual(menu.actions()[0].defaultWidget().text(), "edit")
            child.popup(menu.geometry().topRight())
            self.settle(40)
            graph_menus.settle(child, menu, frame)
            self.assertTrue(frame.contains(child.geometry()), (corner, child.geometry()))
            child.close()
            menu.close()
            self.settle()

    def test_luna_in_front_of_a_graph_is_a_header_tag_and_survives_every_folder_action(self):
        p = self.page
        self.assertEqual(p.remark.text(), "")
        step = dict(type="luna", mode="apply", repairs=False, context=False)
        manifest = self.folder / ".chain.json"
        manifest.write_text(json.dumps(dict(version=1, stages=[step, dict(type="file", name=self.entry)])))
        self.assertTrue(chain.live_graph(self.folder))
        p.refresh_from_disk()
        self.settle()
        self.assertEqual(p.remark.text(), "Luna live editing")
        self.assertTrue(p.remark.isVisible())
        self.assertIn("OpenAI", p.remark.toolTip())
        self.assertNotIn(manifest, p.sidebar.tree.items)  # A hidden file is not a file of the post-processor.
        self.assertNotIn(manifest, p.tab_paths(p.doc))
        p.open_path(self.folder / "edit.py")
        self.type("def process(value) -> Transcript:\n    return value.map(str.title)\n")
        p.save()
        self.settle()
        self.assertFalse(p.unsaved, self.said())
        self.assertTrue(chain.live_graph(self.folder))
        with patch.object(graph_new.Clone, "exec", lambda dialog: 1):
            p.clone(self.folder)
        self.settle()
        copy = self.files / "journal-copy"
        self.assertEqual(p.doc.path, copy / self.entry, self.said())
        self.assertTrue(chain.live_graph(copy))
        self.assertEqual(p.remark.text(), "Luna live editing")
        with patch.object(graph_actions.QInputDialog, "getText", return_value=("diary", True)):
            p.rename(copy)
        self.settle()
        renamed = self.files / "diary"
        self.assertTrue(chain.live_graph(renamed), self.said())
        self.assertEqual(p.doc.path, renamed / self.entry)
        self.assertEqual(p.remark.text(), "Luna live editing")
        p.sidebar.tree.setCurrentItem(self.row(renamed))
        p.tree_key("trash")
        self.settle()
        self.assertFalse(renamed.exists(), self.said())
        self.assertTrue(chain.live_graph(self.folder))

    def test_a_post_processor_written_while_studio_is_open_can_be_opened_beside_a_draft(self):
        p = self.page
        code = self.folder / "edit.py"
        p.open_path(code)
        draft = "def process(value) -> Transcript:\n    return value.map(str.swapcase)\n"
        self.type(draft)
        studio.make_processor(self.home, "by-voice")
        done = []
        deep_links.show_profile(p, "by-voice", lambda: done.append(True))  # What the voice assistant's "open" does.
        self.settle(60)
        made = self.files / "by-voice"
        self.assertEqual(done, [True], self.said())
        self.assertEqual(self.row(made).role, "processor")
        self.assertEqual(p.doc.path, made / self.entry)
        self.assertEqual(p.docs[code].source, draft)
        self.assertTrue(p.docs[code].dirty)
        self.assertTrue(self.row(code).unsaved)
        self.assertNotEqual(code.read_text(), draft)
        p.open_path(code)
        self.settle()
        self.assertEqual(p.source.code.text(), draft)

    def test_trash_moves_a_whole_post_processor_and_opens_what_is_left(self):
        p = self.page
        other = studio.make_processor(self.home, "terminal").path.parent
        p.refresh_from_disk()
        p.open_path(other)
        self.settle()
        p.sidebar.tree.setCurrentItem(self.row(other))
        p.tree_key("trash")
        self.settle()
        self.assertFalse(other.exists(), self.said())
        self.assertNotIn(other, p.sidebar.tree.items)
        self.assertEqual(p.doc.path, self.graph)
        self.assertEqual(self.home.preset(), "journal")

    # Chat ----------------------------------------------------------------------------------------

    def ask(self, words):
        chat = self.page.chat
        chat.input.setPlainText(words)
        chat.go.click()
        self.settle(60)
        return chat.cards[-1] if chat.cards else None

    def test_chat_sends_exactly_what_reads_lists_and_states_the_chosen_limit(self):
        p = self.page
        chat = p.chat
        QTest.keyClick(p, Qt.Key_3, Qt.AltModifier)
        self.settle()
        self.assertEqual(p.sidebar.tabs.key, "chat")
        self.assertTrue(chat.isVisible())
        self.assertEqual(chat.reads, [self.folder])
        self.assertEqual(chat.may.itemText(1), "Only the selected node and its prompt")
        p.canvas.scene().clearSelection()
        p.diagram_action("pick", None)
        chat.set_target()
        self.assertEqual([chat.may.itemText(i) for i in range(chat.may.count())],
                         ["Only journal", "A new post-processor", "Nothing, just answer"])
        self.assertEqual(chat.count.text(), "Sends 2 files to OpenAI…")
        self.assertTrue(chat.empty.isVisible())
        self.assertEqual([button.kind for button in chat.starters], ["none", "new", "new"])
        chat.starters[0].click()
        self.assertEqual(chat.input.toPlainText(), "What does journal do, step by step?")
        self.assertEqual(chat.may.currentData(), "none")
        chat.limit("folder")
        other = studio.make_processor(self.home, "terminal").path.parent
        p.refresh_from_disk()
        chat.attach([other / "edit.py"])
        self.assertEqual(chat.reads, [self.folder, other / "edit.py"])
        self.assertEqual(chat.count.text(), "Sends 3 files to OpenAI…")
        chat.input.setPlainText("Make it shorter")
        chat.preview.click()
        self.settle()
        self.assertTrue(p.reviewing())
        self.assertTrue(chat.isVisible() and chat.input.isVisible())  # The conversation stays beside the review.
        # One bright Send while the request is read: the one beside it. The other leads back.
        self.assertEqual((chat.go.text(), chat.go.objectName()), ("Back to editing", ""))
        self.assertEqual(chat.reader.send.text(), "Send to OpenAI   ↵")
        chat.go.click()
        self.settle()
        self.assertFalse(p.reviewing())
        self.assertFalse(self.provider.sent)
        self.assertEqual((chat.go.text(), chat.go.objectName()), ("Send   ↵", "primary"))
        chat.input.clear()
        self.assertTrue(chat.count.isEnabled())  # What would be sent can be read before a word is typed.
        chat.input.setPlainText("Make it shorter")
        chat.count.click()
        self.settle()
        groups = [chat.reader.files.topLevelItem(i) for i in range(chat.reader.files.topLevelItemCount())]
        self.assertEqual([(g.text(0), [g.child(i).text(0) for i in range(g.childCount())]) for g in groups],
                         [("journal", [self.entry, "edit.py"]), ("terminal", ["edit.py"]),
                          ("Also sent", ["Your request", "GRUVE guide"])])
        pages = [title for title, _, _ in chat.reader.pages]
        self.assertEqual(pages, [f"journal/{self.entry}", "journal/edit.py", "terminal/edit.py", "Your request",
                                 "GRUVE guide"])
        request = dict((title, text) for title, text, _ in chat.reader.pages)["Your request"]
        self.assertIn("You may change or add files only inside journal/.", request)
        self.assertIn("3 files", chat.reader.count.text())
        self.assertFalse(self.provider.sent)
        chat.back()
        self.assertFalse(p.reviewing())
        card = self.ask("Make it shorter")
        (writer, payload), = self.provider.sent
        self.assertEqual(list(payload["files"]), [f"journal/{self.entry}", "journal/edit.py", "terminal/edit.py"])
        self.assertEqual(payload["attached"], ["journal/", "terminal/edit.py"])
        self.assertEqual(payload["request"], request)
        self.assertNotIn("previous", payload)
        self.assertEqual(card.words.text(), "Nothing to change.")
        self.assertIsNone(card.take)
        self.ask("And again")
        self.assertEqual(self.provider.sent[-1][1]["previous"],
                         [{"request": "Make it shorter", "summary": "Nothing to change."}])
        chat.fresh.click()
        self.assertEqual(chat.reads, [self.folder])
        self.assertFalse(chat.cards)
        self.ask("Start over")
        self.assertNotIn("previous", self.provider.sent[-1][1])

    def test_files_outside_the_limit_are_left_out_unless_ticked_and_the_one_in_use_is_named(self):
        p = self.page
        chat = p.chat
        p.sidebar.tab("chat")
        code = self.folder / "edit.py"
        other = studio.make_processor(self.home, "terminal").path.parent
        p.refresh_from_disk()
        # The library refuses a reply that touches a file that was not sent. Nothing can be used then.
        self.provider.reply("Changed both.", {"journal/edit.py": "def process(v) -> Transcript: return v\n",
                                              "terminal/edit.py": "def process(v) -> Transcript: return None\n"})
        self.assertIsNone(self.ask("Tidy"))
        self.assertEqual(chat.input.toPlainText(), "Tidy")
        self.assertFalse(any(doc.dirty for doc in p.docs.values()))
        # A file that was sent for reading can come back changed. The limit was the open folder, so that
        # file is listed apart, and one click on Use as draft takes only what the request allowed.
        chat.attach([other / "edit.py"])
        card = self.ask("Tidy")
        self.assertEqual(card.reply.outside, (other / "edit.py",))
        self.assertEqual(card.headings[0], "Changes  ·  journal, in use for dictation  ·  1 file")
        self.assertTrue(card.headings[1].startswith("Outside “May change”"))
        self.assertIn("journal, which is in use for dictation", card.state.text())
        self.assertIn("1 file outside “May change” is left out", card.state.text())
        self.assertEqual([tick.text() for tick in card.ticks.values()], ["terminal/edit.py"])
        self.assertFalse(card.ticks[other / "edit.py"].isChecked())
        self.assertTrue(card.take.isEnabled())
        card.review.click()
        self.settle()
        rows = {}
        for index in range(chat.reader.files.topLevelItemCount()):
            group = chat.reader.files.topLevelItem(index)
            rows.update({group.child(i).path: group.child(i) for i in range(group.childCount())})
        self.assertEqual({path.parent.name: row.text(1).strip() for path, row in rows.items()},
                         {"journal": "changed", "terminal": "outside"})
        self.assertEqual(rows[other / "edit.py"].checkState(0), Qt.Unchecked)
        self.assertEqual(chat.reader.count.text(), "1 file changed, 1 left out")
        self.assertIn("in use for dictation", chat.reader.warning.text())
        self.assertFalse(chat.reader.explain.isVisible())  # The reply's words are in the conversation beside it.
        rows[other / "edit.py"].setCheckState(0, Qt.Checked)  # Ticking it here ticks it on the card too.
        self.assertTrue(card.ticks[other / "edit.py"].isChecked())
        self.assertEqual(chat.reader.count.text(), "2 files changed")
        card.ticks[other / "edit.py"].setChecked(False)
        self.assertEqual(card.reply.included, set())
        chat.back()
        card.take.click()
        self.settle()
        self.assertNotIn(other / "edit.py", p.docs)
        self.assertTrue(p.docs[code].dirty)
        self.assertEqual([path for path, doc in p.docs.items() if doc.dirty], [code])
        self.assertIn("1 file outside “May change” was left out", card.state.text())
        self.assertFalse(card.take.isEnabled())
        p.discard_changes(code)
        self.settle()
        # Ticked, the outside file is used as well, and it is still only a draft.
        card = self.ask("Tidy again")
        card.ticks[other / "edit.py"].setChecked(True)
        self.assertNotIn("left out", card.state.text())
        card.take.click()
        self.settle()
        self.assertTrue(p.docs[other / "edit.py"].dirty)
        self.assertEqual((other / "edit.py").read_text(), studio.STARTER)
        for path in (code, other / "edit.py"):
            p.discard_changes(path)
        self.settle()
        # With nothing allowed, nothing can be used until a file is ticked.
        chat.limit("none")
        card = self.ask("Just tell me")
        self.assertEqual(len(card.reply.outside), 2)
        self.assertFalse(card.take.isEnabled())
        chat.limit("folder")
        self.provider.reply("Shorter.", {"journal/edit.py": "def process(v) -> Transcript: return v\n"})
        card = self.ask("Tidy only here")
        self.assertTrue(card.take.isEnabled(), card.state.text())
        self.assertEqual(card.reply.outside, ())
        card.review.click()
        self.settle()
        self.assertTrue(p.reviewing())
        self.assertIn("+def process(v) -> Transcript: return v", chat.reader.source.toPlainText())
        self.assertNotIn("+++", chat.reader.source.toPlainText())
        self.assertEqual((chat.reader.title.text(), chat.reader.count.text()), ("Review 1 file", "1 file changed"))
        QTest.keyClick(chat.reader.files, Qt.Key_Return)  # Enter takes the highlighted step.
        self.settle()
        self.assertFalse(p.reviewing())
        self.assertTrue(p.docs[code].dirty)
        self.assertEqual(code.read_text(), studio.STARTER)
        self.assertEqual((len(p.unsaved), p.tag.toolTip()), (1, "1 unsaved file"))
        self.assertFalse(card.take.isEnabled())
        p.save()
        self.settle()
        self.assertEqual(code.read_text(), "def process(v) -> Transcript: return v\n")

    def test_a_proposed_new_post_processor_is_a_draft_folder_until_save_publishes_it(self):
        p = self.page
        chat = p.chat
        p.sidebar.tab("chat")
        chat.may.setCurrentIndex(chat.may.findData("new"))
        chat.may.activated.emit(chat.may.currentIndex())
        new = self.files / "journal-terse"
        self.provider.reply("A terse clone.", {f"journal-terse/{self.entry}": self.graph.read_text(),
                                               "journal-terse/edit.py": studio.NEW_FUNCTION})
        card = self.ask("Clone this as journal-terse")
        self.assertIn("Do not change any existing file", self.provider.sent[-1][1]["request"])
        self.assertEqual(card.state.text(), "")
        card.review.click()
        self.settle()
        folder = chat.reader.files.topLevelItem(0)
        self.assertEqual((folder.text(0), folder.text(1).strip(), folder.childCount()), ("journal-terse", "new", 2))
        self.assertEqual(chat.reader.count.text(), "2 new files")
        self.assertEqual(chat.reader.accept.text(), "Use as draft")
        self.assertEqual(card.headings, ["New  ·  journal-terse  ·  2 files"])
        self.assertTrue(card.busy.isVisible() and not card.take.isVisible())  # Its buttons are in the review now.
        self.assertNotIn("@@", chat.reader.source.toPlainText())
        chat.back()
        card.take.click()
        self.settle()
        self.assertFalse(new.exists())
        self.assertEqual(p.doc.path, new / self.entry)
        self.assertTrue(p.doc.pending)
        self.assertEqual(self.row(new).role, "processor")
        self.assertFalse(p.use_button.isEnabled())
        p.save()
        self.settle()
        self.assertEqual((new / "edit.py").read_text(), studio.NEW_FUNCTION, self.said())
        self.assertFalse(p.doc.pending)
        self.assertEqual(self.home.preset(), "journal")
        self.assertTrue(p.use_button.isEnabled())

    def test_the_conversation_works_without_any_window(self):
        talk = Conversation(self.files)
        draft = talk.prepare({}, [self.folder], "  Shorten it  ", Scope("folder", self.folder))
        self.assertEqual(draft.words, "Shorten it")
        self.assertIn("only inside journal/", json.loads(draft.payload)["request"])
        proposal = asyncio.run(talk.ask("writer", draft))
        self.assertEqual(talk.record(draft, proposal).outside, ())
        other = self.files / "elsewhere" / "edit.py"
        inside = self.folder / "edit.py"
        stray = author.Proposal(draft.context, "Moved.", {other: "x", inside: "y"})
        reply = talk.record(draft, stray)
        self.assertEqual((reply.inside, reply.outside), ((inside,), (other,)))
        self.assertEqual(list(reply.chosen().changes), [inside])  # What is used leaves the stray file out,
        reply.include(other)
        self.assertEqual(list(reply.chosen().changes), [other, inside])  # until it is included by hand.
        reply.include(other, False)
        reply.include(self.files / "never-proposed.py")
        self.assertEqual(list(reply.chosen().changes), [inside])
        self.assertEqual(reply.touches(self.folder), [inside])  # An existing file of the folder in use.
        self.assertEqual(reply.touches(other.parent), [])
        self.assertEqual(reply.touches(None), [])
        stray = author.Proposal(draft.context, "Moved.", {other: "x"})
        self.assertEqual(Scope("none").outside(stray), [other])
        whole = author.Proposal(draft.context, "", {other: "x", other.with_name(self.entry): "y"})
        self.assertEqual(whole.created, (other.parent,))
        self.assertEqual(Scope("new").outside(whole), [])
        self.assertEqual(Scope("files", frozenset({other})).outside(stray), [])
        self.assertEqual(len(talk.prepare({}, [], "More", Scope()).previous), 2)
        talk.clear()
        self.assertEqual(talk.prepare({}, [], "More", Scope()).previous, ())

    # Docs ----------------------------------------------------------------------------------------

    def test_docs_pins_the_guide_and_opens_definitions_as_read_only_tabs(self):
        p = self.page
        QTest.keyClick(p, Qt.Key_2, Qt.AltModifier)
        self.settle()
        docs = p.reference
        self.assertTrue(docs.isVisible())
        self.assertEqual(docs.names.item(0).text(), "Authoring guide")
        self.assertEqual((docs.use.text(), docs.jump.text()), (self.insert, "Definition F12"))
        docs.names.setCurrentRow(0)
        docs.jump.click()
        self.settle()
        self.assertTrue(p.doc.readonly)
        self.assertEqual(p.doc.path.name, "AUTHORING.md")
        # The guide is a page to read: rendered, named, marked read-only once, with a way back.
        self.assertTrue(p.source.reader.isVisible())
        self.assertFalse(p.source.code.isVisible())
        self.assertNotIn("**", p.source.reader.toPlainText())
        self.assertEqual((p.full_title, p.tag.text()), ("Authoring guide", "Read-only"))
        self.assertIn("Back to journal", p.offer.text())
        self.assertFalse(p.save_button.isVisible() or p.use_button.isVisible() or p.view.isVisible())
        self.assertFalse(p.sidebar.node.isEnabled())
        self.assertTrue(p.sidebar.create.isEnabled())
        p.offer.click()
        self.settle()
        self.assertEqual(p.doc.path, self.graph)
        self.assertTrue(p.source.code.isVisible())
        p.open_path(self.folder / "edit.py")
        before = p.source.code.text()
        docs.names.setCurrentRow(docs.names.count() - 1)
        docs.use.click()
        self.settle()
        self.assertNotEqual(p.source.code.text(), before)
        self.assertTrue(p.docs[self.folder / "edit.py"].dirty)

    SEND = ("from gruve.post import Conversation, Transcript, endpoints\n\n\n"
            "async def process(said: Transcript) -> Transcript:\n"
            "    chat = Conversation(system='Fix it.')\n    chat.append_user(said.text or '')\n"
            "    reply = await {call}\n    return said.with_text(reply.text)\n")

    def form(self, call, imports="Transcript"):
        source = self.SEND.format(call=call).replace("Transcript, endpoints", imports + ", endpoints")
        found, = calls(source)
        return source, found, ModelDialog(self.page, found)

    def names(self, field):
        return [field.itemText(i) for i in range(field.count())]

    def values(self, field):
        return [field.itemData(i) for i in range(field.count())]

    def test_the_form_reads_only_a_written_out_request_and_changes_only_that_call(self):
        self.assertEqual(calls(studio.NEW_FUNCTION), ())
        source, call, dialog = self.form("endpoints.OPENAI_RESPONSES.send(chat, model='gpt-6-luna', tier=Tier.PRIORITY, headers=mine)")
        source = source.replace("Transcript, endpoints", "Tier, Transcript, endpoints")
        call, = calls(source)
        self.assertEqual(at_cursor(source, 6, 30), call)
        self.assertIsNone(at_cursor(source, 4, 10))
        self.assertEqual((call.operation, call.options["endpoint"], call.options["tier"].name), ("send", "OPENAI_RESPONSES", "PRIORITY"))
        dialog = ModelDialog(self.page, call)
        self.assertEqual(call.rewrite(source, dialog.options()), source)
        dialog.endpoint.setCurrentIndex(dialog.endpoint.findData("ANTHROPIC_MESSAGES"))
        updated = call.rewrite(source, dialog.options())
        # The tier belonged to the other endpoint. Her own headers= and the conversation stay as written.
        self.assertIn("    reply = await endpoints.ANTHROPIC_MESSAGES.send(chat, model=\"claude-haiku-5-5\", headers=mine)\n", updated)
        self.assertEqual(calls(updated)[0].options["endpoint"], "ANTHROPIC_MESSAGES")
        # A model or an endpoint that is computed stays in the editor.
        self.assertEqual(calls(self.SEND.format(call="endpoints.OPENAI_RESPONSES.send(chat, model=name_from_env())")), ())
        self.assertEqual(calls(self.SEND.format(call="pick().send(chat, model='gpt-6-luna')")), ())
        self.assertEqual(calls(source.replace("from gruve.post import", "from another import")), ())
        self.assertEqual(calls(source + "endpoints = something_else\n"), ())
        alias = source.replace("Transcript, endpoints", "Transcript, endpoints as to").replace("endpoints.OPENAI_RESPONSES", "to.OPENAI_RESPONSES")
        self.assertIn("await to.ANTHROPIC_MESSAGES.send(chat, model=", calls(alias)[0].rewrite(alias, dialog.options()))
        # The supplied cleaners write their request out, so they get the same form.
        shipped, = calls((self.files / "cleanup-haiku" / "10-cleanup.py").read_text())
        self.assertEqual((shipped.options["endpoint"], shipped.options["model"]), ("ANTHROPIC_MESSAGES", "claude-haiku-5-5"))
        self.assertEqual(definition("send")[0].name, "endpoints.py")
        self.assertEqual(definition("ask")[0].name, "judges.py")
        self.assertEqual(definition("endpoints"), (Path(catalog.__file__).with_name("endpoints.py").resolve(), 0))

    def test_text_and_decision_endpoints_are_never_in_the_same_list_and_each_says_where_it_goes(self):
        text = ModelDialog(self.page, calls(studio.NEW_MODEL)[0])
        self.assertEqual(self.values(text.endpoint),
                         ["ANTHROPIC_MESSAGES", "OPENAI_RESPONSES", "OPENAI_COMPLETIONS", "CODEX_RESPONSES", "OPENROUTER_COMPLETIONS", "OPENROUTER_RESPONSES", "XAI_COMPLETIONS",
                          "NEOPROXY"])
        self.assertEqual(text.endpoint.currentText(), "OPENAI_RESPONSES")
        self.assertEqual(text.goes.text(), "OPENAI_RESPONSES: POST https://api.openai.com/v1/responses · Responses protocol · "
                                           "paid by the saved openai key")
        # The list shows the constant alone, so nothing is cut. The address is on the line below it.
        self.assertEqual(self.names(text.endpoint), self.values(text.endpoint))
        text.endpoint.setCurrentIndex(text.endpoint.findData("CODEX_RESPONSES"))
        self.assertIn("chatgpt.com/backend-api/codex/responses", text.goes.text())
        self.assertEqual(text.model.currentText(), "gpt-6-luna")  # The same company, so the model stays.
        self.assertEqual(self.values(text.tier), [None, "priority", "ultrafast"])
        self.assertIn("ChatGPT subscription", text.goes.text())
        text.endpoint.setCurrentIndex(text.endpoint.findData("OPENROUTER_COMPLETIONS"))
        self.assertEqual((text.model.currentText(), text.model.count()), ("", 0))  # No list, and no invented name.
        self.assertEqual(text.model.lineEdit().placeholderText(), "Choose or type a model")
        self.assertFalse(text.form.isRowVisible(text.tier))
        text.accept()
        self.assertEqual((text.result(), text.problem.text()), (0, "Enter a model name."))
        scoring, = calls(studio.NEW_SCORE)
        dialog = ModelDialog(self.page, scoring)
        self.assertEqual(scoring.operation, "judge")
        self.assertEqual(self.values(dialog.endpoint), ["OPENAI_DECISIONS", "OPENROUTER_DECISIONS"])
        self.assertEqual(dialog.options(), {"endpoint": "OPENAI_DECISIONS", "model": "gpt-6-luna"})
        for row in (dialog.effort, dialog.thinking, dialog.tier, dialog.cache):
            self.assertFalse(dialog.form.isRowVisible(row))
        dialog.endpoint.setCurrentIndex(1)
        modified = scoring.rewrite(studio.NEW_SCORE, dialog.options())
        self.assertIn('judges.ask(endpoints.OPENROUTER_DECISIONS, "Is the speaker asking a question?",', modified)
        self.assertIn('model="typesafe/jev-1.16")', modified)
        dialog.endpoint.setCurrentIndex(0)
        self.assertEqual((dialog.model.count(), dialog.model.currentText()), (1, "gpt-6-luna"))

    def test_each_request_in_a_file_has_its_own_form(self):
        source = ("from gruve.post import endpoints, judges\n"
                  "async def process(said) -> None:\n"
                  "    p = await judges.pick_one(endpoints.OPENROUTER_DECISIONS, choices, said.text, model='typesafe/jev-1.16')\n"
                  "    await endpoints.OPENROUTER_COMPLETIONS.send(chat, model='openai/gpt-6-luna')\n")
        judge, send = calls(source)
        self.assertEqual((judge.operation, send.operation), ("judge", "send"))
        dialog = ModelDialog(self.page, judge)
        self.assertEqual(judge.rewrite(source, dialog.options()), source)
        dialog.endpoint.setCurrentIndex(0)
        rewritten = judge.rewrite(source, dialog.options())
        self.assertIn('judges.pick_one(endpoints.OPENAI_DECISIONS, choices, said.text, model="gpt-6-luna")', rewritten)
        self.assertEqual(calls(rewritten)[1].options, send.options)

    def test_the_form_lists_what_the_provider_lists_and_offers_what_the_endpoint_and_model_take(self):
        listed(self)
        source, call, dialog = self.form('endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5")')
        self.asked.assert_called_once_with("anthropic")
        self.assertEqual(self.names(dialog.model), [entry.id for entry in LISTED["anthropic"]])
        self.assertEqual(dialog.model.currentText(), "claude-opus-5-5")
        self.assertEqual(dialog.model.itemData(0, Qt.ToolTipRole), "Claude Sonnet 5.6")
        self.assertEqual(self.names(dialog.thinking), ["Not set", "ADAPTIVE"])
        self.assertEqual(self.names(dialog.effort), ["Not set", "LOW", "MEDIUM", "HIGH", "XHIGH", "MAX"])
        self.assertEqual(self.names(dialog.tier), ["Not set", "AUTO", "STANDARD_ONLY"])
        self.assertEqual(dialog.options(), dict(endpoint="ANTHROPIC_MESSAGES", model="claude-opus-5-5", effort=None,
                                                thinking=None, tier=None, cache=False))
        self.assertEqual(call.rewrite(source, dialog.options()), source)
        self.assertIn("7 models from Anthropic, newest first.", dialog.told.text())
        dialog.model.setCurrentText("claude-haiku-5-5")
        self.assertEqual(self.names(dialog.thinking), ["Not set", "ADAPTIVE", "DISABLED"])
        self.assertIn('send(chat, model="claude-haiku-5-5")\n', call.rewrite(source, dialog.options()))
        dialog.effort.setCurrentIndex(dialog.effort.findText("HIGH"))
        dialog.thinking.setCurrentIndex(dialog.thinking.findText("DISABLED"))
        dialog.cache.setCurrentIndex(1)
        changed = call.rewrite(source, dialog.options())
        self.assertIn('send(chat, model="claude-haiku-5-5", effort=Effort.HIGH, thinking=Thinking.DISABLED, cache=True)', changed)
        # The enums it wrote are imported on the file's own import line.
        self.assertIn("from gruve.post import Conversation, Transcript, endpoints, Effort, Thinking\n", changed)
        again, = calls(changed)
        self.assertEqual(again.rewrite(changed, ModelDialog(self.page, again).options()), changed)
        dialog.model.setCurrentText("claude-opus-4-6")  # It has no xhigh. High is kept.
        self.assertEqual((self.names(dialog.effort)[1:], dialog.effort.currentText()), (["LOW", "MEDIUM", "HIGH", "MAX"], "HIGH"))
        dialog.model.setEditText("claude-haiku-4-5")  # The list has only its dated name, and says it takes no effort.
        self.assertFalse(dialog.form.isRowVisible(dialog.effort))
        self.assertIn('send(chat, model="claude-haiku-4-5", thinking=Thinking.DISABLED, cache=True)',
                      call.rewrite(source, dialog.options()))
        dialog.model.setEditText("claude-not-listed")  # Nothing is known, so everything the endpoint takes is offered.
        self.assertEqual(len(self.names(dialog.effort)), 6)
        dialog.endpoint.setCurrentIndex(dialog.endpoint.findData("OPENAI_RESPONSES"))
        self.assertEqual(self.names(dialog.model), [entry.id for entry in LISTED["openai"]])
        self.assertEqual((dialog.model.currentText(), dialog.tier.currentText()), ("gpt-6-luna", "Not set"))
        self.assertFalse(dialog.form.isRowVisible(dialog.thinking))
        self.assertIn('endpoints.OPENAI_RESPONSES.send(chat, model="gpt-6-luna", effort=Effort.HIGH, cache=True)\n',
                      call.rewrite(source, dialog.options()))

    def test_the_form_refuses_what_the_endpoint_refuses_and_says_what_to_change(self):
        listed(self)
        written = 'endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-haiku-5-5", effort="medium", thinking=pick(), max_tokens=900)'
        source, call, dialog = self.form(written)
        # A setting that is computed is not shown and stays as written. One written as text is read.
        self.assertEqual((call.unread, call.options["effort"].name), (("thinking",), "MEDIUM"))
        self.assertFalse(dialog.form.isRowVisible(dialog.thinking))
        self.assertNotIn("thinking", dialog.options())
        self.assertEqual(call.rewrite(source, dialog.options()), source)
        dialog.effort.setCurrentIndex(dialog.effort.findText("LOW"))
        self.assertIn('effort=Effort.LOW, thinking=pick(), max_tokens=900)', call.rewrite(source, dialog.options()))
        # A model typed by hand that the saved list knows takes no such effort: the form stays open.
        source, call, dialog = self.form(
            'endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5", thinking=Thinking.DISABLED)', "Thinking, Transcript")
        self.assertEqual(self.names(dialog.thinking), ["Not set", "ADAPTIVE"])  # Opus refuses DISABLED, so it is not offered.
        self.assertIsNone(dialog.options()["thinking"])
        self.assertIn('send(chat, model="claude-opus-5-5")', call.rewrite(source, dialog.options()))
        with self.assertRaisesRegex(Exception, r"claude-opus-5-5 does not take thinking=Thinking.DISABLED. It takes Thinking.ADAPTIVE."):
            call.rewrite(source, dict(dialog.options(), thinking=call.options["thinking"], effort=None))
        dialog.model.setEditText("  ")
        dialog.accept()
        self.assertEqual((dialog.result(), dialog.problem.isHidden()), (0, False))
        dialog.model.setEditText("claude-opus-5-5")
        self.assertTrue(dialog.problem.isHidden())
        dialog.accept()
        self.assertEqual(dialog.result(), 1)

    def test_a_fresh_list_arrives_without_disturbing_the_form(self):
        source, call, dialog = self.form('endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5")')
        self.assertEqual(self.names(dialog.model), ["claude-opus-5-5"])
        self.asked.return_value = True
        dialog.update_endpoint()
        self.assertEqual(dialog.told.text(), "Asking Anthropic for its models…")
        dialog.model.setEditText("claude-son")
        dialog.effort.setCurrentIndex(dialog.effort.findText("XHIGH"))
        dialog.thinking.setCurrentIndex(dialog.thinking.findText("ADAPTIVE"))
        self.lists.side_effect = lambda provider: (list(LISTED[provider]), 1798000000.0)
        dialog.lister.listed.emit("openai", "", "")  # An answer for a provider she has left changes nothing.
        self.assertEqual(dialog.model.count(), 1)
        dialog.lister.listed.emit("anthropic", "", "")
        self.assertEqual(self.names(dialog.model), [entry.id for entry in LISTED["anthropic"]])
        self.assertEqual((dialog.model.currentText(), dialog.effort.currentText(), dialog.thinking.currentText()),
                         ("claude-son", "XHIGH", "ADAPTIVE"))
        self.assertEqual(dialog.told.text(), "7 models from Anthropic, newest first. Any name can be typed.")
        dialog.lister.listed.emit("anthropic", "Anthropic could not be reached", "")
        self.assertRegex(dialog.told.text(), r"^Anthropic could not be reached\. This list is from [\w ]+ ago\.$")
        self.assertEqual(dialog.model.count(), 7)

    def test_without_a_key_the_form_says_so_in_one_line_and_lists_the_model_in_the_code(self):
        self.asking.stop()  # The real background request, up to the provider call itself.
        refresh = self.enterContext(patch.object(catalog, "refresh", side_effect=catalog.Unavailable(
            "No Anthropic key is saved", "Add one with: gruve keys set anthropic")))
        source, call, dialog = self.form('endpoints.ANTHROPIC_MESSAGES.send(chat, model="claude-opus-5-5")')
        for _ in range(200):
            if "key" in dialog.told.text():
                break
            self.settle(10)
        refresh.assert_called_once_with("anthropic")
        self.assertEqual(dialog.told.text(), "No Anthropic key is saved, so there is no list. "
                                             "Add one with: gruve keys set anthropic. Any name can be typed.")
        self.assertEqual(self.names(dialog.model), ["claude-opus-5-5"])
        self.assertEqual(dialog.lister.asking, set())
        self.assertEqual(call.rewrite(source, dialog.options()), source)

    # Panes and words -----------------------------------------------------------------------------

    def overlapping(self, widgets):
        areas = [(w, QRect(w.mapTo(self.page, QPoint(0, 0)), w.size())) for w in widgets if w.isVisible()]
        return [(a.accessibleName() or a.text(), b.accessibleName() or b.text())
                for i, (a, first) in enumerate(areas) for b, second in areas[i + 1:] if first.intersects(second)]

    def check_fit(self):
        p = self.page
        whole = p.rect()
        header = (p.heading, p.tag, p.view, p.save_button, p.use_button)
        bar = (p.bench.scope, p.bench.input, p.bench.history, p.bench.go)
        inspector = (p.inputs.title, p.inputs.rule, p.inputs.out, p.inputs.trial)
        for group in (header, bar, inspector):
            self.assertFalse(self.overlapping(group))
            for widget in group:
                if widget.isVisible():
                    area = QRect(widget.mapTo(p, QPoint(0, 0)), widget.size())
                    self.assertTrue(whole.contains(area), (widget.accessibleName(), area, whole))
        self.assertGreaterEqual(p.heading.width(), 40)
        self.assertGreaterEqual(p.bench.input.width(), 90)
        self.assertGreaterEqual(p.source.code.height(), 100)
        self.assertGreaterEqual(p.canvas.height(), 96)

    def test_panes_are_real_splitters_and_each_tab_remembers_where_its_handles_were(self):
        p = self.page
        self.assertGreaterEqual(p.side.handleWidth(), 8)
        self.assertGreaterEqual(p.vertical.handleWidth(), 8)
        files = p.side.sizes()
        self.assertLess(abs(files[0] - (264 if p.small() else 300)), 12)
        self.check_fit()
        p.sidebar.tab("chat")
        self.settle(20)
        chat = p.side.sizes()
        self.assertGreaterEqual(chat[0] / sum(chat), .49)
        self.assertLessEqual(chat[0] / sum(chat), .56)
        self.check_fit()
        # Chat on the left, then graph above code on the right. Never three columns.
        self.assertEqual(p.side.count(), 2)
        self.assertLess(p.canvas.mapTo(p, QPoint(0, 0)).y(), p.source.mapTo(p, QPoint(0, 0)).y())
        narrow = [round(sum(chat) * .2), sum(chat) - round(sum(chat) * .2)]
        p.side.setSizes(narrow)
        rows = p.vertical.sizes()
        p.vertical.setSizes([rows[0] + 60, rows[1] - 60])
        self.settle(20)
        dragged, heights = p.side.sizes(), p.vertical.sizes()
        self.assertLessEqual(dragged[0], max(narrow[0] + 8, 372))  # Narrow, down to what the composer needs.
        self.assertGreaterEqual(dragged[0], 360)
        self.check_fit()
        p.sidebar.tab("files")
        self.settle(20)
        self.assertEqual(p.side.sizes(), files)
        p.sidebar.tab("chat")
        self.settle(20)
        self.assertEqual(p.side.sizes(), dragged)
        self.assertEqual(p.vertical.sizes(), heights)
        p.side.reset.emit()
        self.settle(20)
        self.assertGreaterEqual(p.side.sizes()[0] / sum(chat), .49)

    def test_creating_belongs_to_files_and_only_committing_actions_are_mint(self):
        p = self.page
        column = p.sidebar
        for key in ("files", "docs", "chat"):
            column.tab(key)
            self.settle(20)
            self.assertTrue(column.tabs.isVisible(), key)
            self.assertEqual(column.create.isVisible() and column.node.isVisible(), key == "files", key)
        column.tab("files")
        self.settle(20)
        self.assertEqual(column.create.y(), column.node.y())
        self.assertGreater(column.create.width(), column.node.width())
        for button in (column.create, column.node):
            self.assertGreaterEqual(button.width(), button.fontMetrics().horizontalAdvance(button.text()) + 12)
        self.assertEqual([button.text().split()[-1] for button in column.tabs.buttons.values()],
                         ["Files", "Nodes", "Docs", "Chat"])
        self.assertTrue(column.tabs.buttons["nodes"].isHidden())  # It comes with a graph made of nodes.
        # Mint is for the step that commits. Starting something new is a plain button.
        self.assertEqual(column.create.objectName(), "")
        self.assertEqual({p.bench.go.objectName(), p.chat.go.objectName()}, {"primary"})
        self.assertIn(p.use_button.objectName(), ("", "inuse"))
        column.create.click()
        self.settle()
        self.assertFalse(column.create.isEnabled() or column.node.isEnabled())
        self.assertIn("Enter  Create", p.hint)
        p.cancel_create()
        self.settle()
        self.assertTrue(column.create.isEnabled() and column.node.isEnabled())

    def test_the_footer_names_the_keys_of_whatever_has_the_focus(self):
        p = self.page
        self.shell.activateWindow()
        for widget, words in ((p.canvas, "Del  Remove from graph"), (p.sidebar.tree, "F2  Rename"),
                              (p.bench.input, "Enter  Run test")):
            widget.setFocus()
            self.settle()
            if widget.hasFocus():  # Without a window manager the focus may not move at all.
                self.assertIn(words, p.hint, widget.accessibleName())
        p.sidebar.tab("chat")
        self.settle()
        if p.chat.input.hasFocus():
            self.assertIn("Enter  Send", p.hint)
            self.assertNotIn("Open code", p.hint)

    def test_the_footer_never_names_a_key_that_would_be_refused(self):
        p = self.page
        self.shell.activateWindow()
        tree = p.sidebar.tree
        tree.setFocus()
        self.settle()
        if not tree.hasFocus():
            self.skipTest("This platform gives no keyboard focus to a window that was not shown by a person.")
        tree.setCurrentItem(self.row(self.graph))
        self.settle()
        for words in ("F2", "Ctrl+D", "Del"):  # The graph file keeps its name and place.
            self.assertNotIn(words, p.hint)
        self.assertIn("Enter  Open", p.hint)
        QTest.keyClick(tree, Qt.Key_Delete)
        self.settle()
        self.assertTrue(self.graph.exists())
        tree.setCurrentItem(self.row(self.folder / "edit.py"))
        self.settle()
        self.assertIn("F2  Rename", p.hint)
        tree.setCurrentItem(self.row(self.graph))
        p.sidebar.mark(self.row(self.folder / "edit.py"))  # A menu is about the row it was opened on.
        self.assertIn("F2  Rename", p.hint)
        p.sidebar.mark(None)
        self.assertNotIn("F2", p.hint)
        p.canvas.setFocus()
        p.canvas.scene().clearSelection()
        self.settle(30)
        self.assertNotIn("Del", p.hint)
        self.assertIn("F  Zoom to fit", p.hint)
        p.canvas.blocks["said"].setSelected(True)  # The transcript cannot be removed or opened.
        self.settle(30)
        self.assertNotIn("Del", p.hint)
        self.assertNotIn("Open code", p.hint)
        p.canvas.blocks["edit"].setSelected(True)
        p.canvas.blocks["said"].setSelected(False)
        self.settle(30)
        self.assertIn("Del  Remove from graph", p.hint)
        p.reference.names.setCurrentRow(0)
        p.reference.jump.click()
        self.settle(30)
        self.assertEqual(p.doc.path.name, "AUTHORING.md")
        for words in ("Ctrl+S  Save", "Run test", "View"):
            self.assertNotIn(words, p.hint)
        self.assertIn("Esc  Back to journal", p.hint)
        QTest.keyClick(QApplication.focusWidget(), Qt.Key_Escape)
        self.settle(30)
        self.assertEqual(p.doc.path, self.graph)
        self.assertIs(self.shell.current, p)
        p.doc = None
        p.show_blank()
        self.settle()
        self.assertNotIn("Ctrl+S  Save", p.hint)

    def test_a_click_on_a_node_keeps_the_keyboard_on_the_graph(self):
        p = self.page
        self.shell.activateWindow()
        p.canvas.setFocus()
        self.settle()
        if not p.canvas.hasFocus():
            self.skipTest("This platform gives no keyboard focus to a window that was not shown by a person.")
        code = self.folder / "edit.py"
        before = code.read_text()
        block = p.canvas.blocks["edit"]
        spot = p.canvas.mapFromScene(block.mapToScene(QPointF(60, 20)))
        p.canvas.scene().clearSelection()
        self.settle(30)
        QTest.mouseClick(p.canvas.viewport(), Qt.LeftButton, Qt.NoModifier, spot)
        self.settle(60)
        self.assertEqual(p.source.doc.path, code)  # The click showed the node's code,
        self.assertTrue(p.canvas.hasFocus(), QApplication.focusWidget())  # and the keys stayed with the node.
        self.assertIn("Del  Remove from graph", p.hint)
        with patch.object(graph_menus, "show") as shown:
            p.canvas.contextMenuEvent(QContextMenuEvent(QContextMenuEvent.Mouse, spot, p.canvas.mapToGlobal(spot)))
        self.settle(60)
        self.assertTrue(shown.called)
        self.assertTrue(p.canvas.hasFocus(), QApplication.focusWidget())
        QTest.keyClick(QApplication.focusWidget(), Qt.Key_D, Qt.ControlModifier)  # Vim would scroll,
        self.settle(60)
        self.assertEqual(p.source.code.text(), before)
        self.assertIn("edit_copy", p.canvas.blocks, self.said())
        p.canvas.scene().clearSelection()
        p.canvas.blocks["edit"].setSelected(True)
        self.settle(60)
        QTest.keyClick(QApplication.focusWidget(), Qt.Key_Delete)  # and would delete a character.
        self.settle(60)
        self.assertNotIn("edit", p.canvas.blocks, self.said())
        self.assertEqual(p.docs[code].source, before)
        p.canvas.blocks["edit_copy"].setSelected(True)
        self.settle(60)
        self.assertTrue(p.canvas.hasFocus())
        QTest.keyClick(p.canvas, Qt.Key_Return)  # Enter is the way into the code.
        self.settle(60)
        focus = QApplication.focusWidget()
        self.assertTrue(focus is p.source.code or p.source.code.isAncestorOf(focus), focus)
        self.assertIn("Ctrl+S  Save", p.hint)

    def test_right_click_marks_a_row_without_selecting_or_opening_it(self):
        p = self.page
        other = studio.make_processor(self.home, "terminal").path.parent
        p.refresh_from_disk()
        self.settle()
        tree = p.sidebar.tree
        before = (p.doc.path, p.sidebar.path())
        with patch.object(graph_menus, "show") as menu:
            p.sidebar.context_menu(tree.visualItemRect(self.row(other)).center())
        self.assertTrue(menu.called)
        self.assertEqual(titles(menu.call_args[0][1])[0], ["terminal/"])
        self.assertIs(tree.marked, self.row(other))
        self.assertFalse(self.row(other).isSelected())
        self.assertEqual((p.doc.path, p.sidebar.path()), before)
        p.sidebar.mark(None)
        # With nothing open, no row looks open and the pane offers the two ways on.
        p.doc = None
        p.show_blank()
        self.settle()
        self.assertIsNone(p.sidebar.path())
        self.assertEqual(p.reopen.text(), "Open journal")
        self.assertTrue(p.reopen.isVisible() and p.fresh.isVisible())
        p.reopen.click()
        self.settle()
        self.assertEqual(p.doc.path, self.graph)

    def test_no_word_of_the_old_design_is_left_on_screen_or_in_these_files(self):
        p = self.page
        marker = ".post" + ".py"
        for key in ("files", "docs", "chat"):
            p.sidebar.tab(key)
            self.settle()
            shown = [w.text() for w in p.findChildren(QLabel)] + [w.text() for w in p.findChildren(QAbstractButton)]
            shown += [w.toolTip() for w in p.findChildren(QAbstractButton)]
            for word in ("Assist", "Apply", "Reference", marker):
                self.assertFalse([text for text in shown if word in text], (key, word))
        owned = [*HERE.glob("graph_*.py"), HERE / "theme.py", Path(__file__)]
        self.assertFalse([path.name for path in owned if marker in path.read_text()])
        self.assertFalse((HERE / "graph_assist.py").exists())


class SmallWindow(Workspace):
    """The same behaviour in the smallest window that Studio is asked to fit."""
    size = QRect(0, 0, 972, 791)
    insert = "Insert"

    def test_the_small_window_shortens_labels_instead_of_clipping_them(self):
        p = self.page
        self.assertTrue(p.small())
        self.assertLess(abs(p.side.sizes()[0] - 264), 12)
        self.assertEqual(p.bench.history.text().strip(), chr(0xf1da))
        self.check_fit()
        other = studio.make_processor(self.home, "a-rather-long-post-processor-name-for-meeting-notes").path
        p.refresh_from_disk()
        p.open_path(other.parent)
        self.settle(20)
        # The button that changes what dictation runs keeps all of its words. The long name gives way.
        self.assertEqual(p.use_button.text(), "Use for dictation")
        self.assertGreaterEqual(p.use_button.width(), p.use_button.fontMetrics().horizontalAdvance("Use for dictation") + 12)
        self.assertLess(p.heading.width(), p.heading.sizeHint().width())
        p.open_path(self.graph)
        self.settle(20)
        self.assertEqual(p.heading.width(), p.heading.sizeHint().width())
        loose = self.files / "lone.py"  # A short name is never cut while there is free room beside it.
        loose.write_text(studio.STARTER)
        loose.chmod(0o700)
        p.refresh_from_disk()
        p.open_path(loose)
        self.settle(20)
        self.assertEqual(p.heading.width(), p.heading.sizeHint().width())
        self.assertEqual(p.offer.text(), "Make a post-processor…")
        self.assertTrue(p.offer.isVisible())
        self.assertGreaterEqual(p.offer.width(), p.offer.sizeHint().width())
        p.open_path(other.parent)
        self.settle(20)
        self.check_fit()
        p.sidebar.tab("chat")
        self.settle(20)
        self.check_fit()
        self.assertEqual(p.use_button.text(), "Use for dictation")
        self.assertGreaterEqual(p.side.sizes()[0], 360)
        chat = p.chat
        # A short window folds the list of files into one line, and Edit… unfolds it.
        self.assertTrue(chat.compact() and chat.brief.isVisible() and not chat.add.isVisible())
        self.assertIn("1 source", chat.sources.text())
        chat.unfold.click()
        self.settle()
        self.assertTrue(chat.add.isVisible())
        self.assertEqual(chat.unfold.text(), "Done")
        for widget in (chat.add, chat.go, chat.count, chat.may):
            area = QRect(widget.mapTo(chat, QPoint(0, 0)), widget.size())
            self.assertTrue(chat.rect().contains(area), (widget.accessibleName(), area))
        chat.unfold.click()
        small = chat.input.height()
        chat.input.setPlainText("one\ntwo\nthree\nfour")  # The box grows with what is typed.
        self.assertGreater(chat.input.height(), small)
        chat.input.clear()
        self.assertEqual(chat.input.height(), small)
        # A proposal that waits keeps its buttons in sight under the conversation.
        self.provider.reply("Shorter.", {f"{other.parent.name}/luna.py": "def process(v) -> Transcript: return v\n"})
        chat.input.setPlainText("Shorten it")
        chat.go.click()
        self.settle(60)
        self.assertTrue(chat.pinned.isVisible(), self.said())
        self.assertEqual(chat.pin_words.text(), "1 file proposed")
        chat.pin_drop.click()
        self.settle()
        self.assertFalse(chat.pinned.isVisible())
        self.assertFalse(any(doc.dirty for doc in p.docs.values()))
        p.sidebar.tab("files")
        p.new_processor()
        self.settle(20)
        sheet = p.creator
        for button in (sheet.cancel, sheet.create):
            area = QRect(button.mapTo(p, QPoint(0, 0)), button.size())
            self.assertTrue(p.rect().contains(area), area)
        # The Creates box has no room here. One line above the buttons says the same.
        self.assertFalse(sheet.side.isVisible())
        self.assertTrue(sheet.brief.isVisible())
        self.assertEqual(sheet.brief.text(), "Creates untitled/ with main.graph.coco")


if __name__ == "__main__":
    unittest.main()
