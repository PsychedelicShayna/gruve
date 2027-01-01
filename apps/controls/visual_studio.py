"""How the visual editor lives in Studio: a page of its own on the right, and a Nodes tab on the left."""
from ...nodes import store
from ...nodes.spec import NodeProblem
from ...shape.filters.stages import DRAWING, ENTRY
from .visual_editor import VisualEditor

KEYS = ("Space  Find a node", "Right-click  Menu", "Double-click  Go inside", "F  Zoom to fit", "Ctrl+Z  Undo", "Ctrl+Enter  Try it")


class Drawn:
    """The part of Studio that opens graphs made of nodes. Python post-processors never come here."""
    visual = None

    def drawing_of(self, path):
        """The folder of a graph made of nodes, when this path is that folder or the graph itself."""
        folder = path if path.is_dir() else path.parent if path.name in (ENTRY, DRAWING) else None
        return folder if folder is not None and folder.parent == self.root and store.is_visual(folder) else None

    def drawing_open(self):
        return self.visual is not None and self.book.currentWidget() is self.visual

    def either(self, name, other):
        """A key does the same thing on both kinds of page."""
        return lambda: getattr(self.visual, name)() if self.drawing_open() else other()

    def open_drawing(self, folder):
        if self.visual is None:
            self.visual = editor = VisualEditor(self.root, embedded=True)
            self.book.addWidget(editor)
            self.sidebar.add_nodes(editor.palette_list)
            editor.applied.connect(lambda doc: self.use_drawing())
            editor.saved.connect(self.drawing_saved)
            editor.changed.connect(self.drawing_status)
            editor.reveal.connect(lambda: self.show_panel("right", True))
            editor.properties.setVisible(not (self.home.root / "studio-hide-right").exists())
        known = self.visual.levels and self.visual.levels[0].doc.path == folder / DRAWING
        if not known:
            try:
                self.visual.open(folder)
            except NodeProblem as error:
                raise ValueError(f"{folder.name} cannot be drawn. {error}") from None
        self.doc = None
        self.book.setCurrentWidget(self.visual)
        self.sidebar.show_nodes(True)
        self.sidebar.reveal(folder)
        self.sidebar.show_open(folder)
        self.initial = self.visual.canvas
        self.visual.canvas.setFocus()
        self.panels_changed()
        self.drawing_status()

    def drawing_status(self):
        if self.drawing_open() and self.visual.levels:
            folder = self.visual.levels[0].doc.path.parent
            self.visual.show_use(self.active == folder.name)
            self.sidebar.create.setEnabled(True)
            self.sidebar.node.setEnabled(True)
            self.show_keys()

    def drawing_saved(self, doc):
        self.refresh()
        self.session.saved.emit()

    def use_drawing(self):
        """Save what is shown and use it. A graph that cannot run yet is not taken into use."""
        editor = self.visual
        name = editor.levels[0].doc.path.parent.name
        editor.leave(0)
        if editor.at:
            return
        if editor.typing.problems:
            editor.canvas.choose()
            self.show_panel("right", True)
            editor.say("This cannot run yet. What is left to do is listed on the right.", "#ffda80")
        elif not editor.dirty() or editor.save():
            self.safe(lambda: self.use_for_dictation(name))
