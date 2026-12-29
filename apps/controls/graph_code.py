"""Vim, completions and the functions actually called by the open Python file."""
import re

from PySide6.QtCore import QEvent, Qt, QTimer, Signal
from PySide6.QtWidgets import QDialog, QMenu, QTabBar, QWidget

from ..editor import CodeEditor
from ...post.files import references
from . import graph_reference as ref
from .insertion import bind_insert
from .script_editor import services
from .theme import Button, box, line


class Source(QWidget):
    action = Signal(str, object)

    def __init__(self, page):
        super().__init__()
        self.page = page
        self.doc = None
        self.opening = False
        self.tabs = QTabBar()
        self.tabs.setAccessibleName("Source files for this node")
        self.tabs.setElideMode(Qt.ElideMiddle)
        self.tabs.setExpanding(False)
        self.tabs.setUsesScrollButtons(True)
        self.tabs.setDrawBase(False)
        self.tabs.setStyleSheet("""
            QTabBar::tab { color:#abb9ca; padding:5px 9px; border-bottom:2px solid #303e51; }
            QTabBar::tab:selected { color:#c5f5e7; background:#203338; border-bottom-color:#82e6c1; }
            QTabBar::tab:hover:!selected { color:#edf4ff; background:#273342; }
        """)
        self.tabs.currentChanged.connect(self.select_tab)
        shared = services(page.shell)
        self.code = code = CodeEditor(shared, vim=getattr(shared, "wants_vim", True))
        code.surface.setAccessibleName("Post-processor source")
        code.surface.viewport().installEventFilter(self)
        self.model = Button("Model…", self.choose_model, name="Edit model arguments")
        self.more = Button("•••", self.options, name="Source actions")
        self.more.setToolTip("Definition, linked files and voice insertion")
        self.insert = bind_insert(page, code, lambda: self.doc and (self.doc.path, self.doc.stamp))
        self.vim = Button("Vim", self.toggle_vim)
        self.vim.setCheckable(True)
        self.vim.setChecked(code.wants_vim)
        column = box(self, vertical=True, gap=6)
        column.addLayout(line((self.tabs, 1), self.model, self.vim, self.more, gap=4))
        column.addWidget(code, 1)
        self.timer = QTimer(self, interval=160, singleShot=True)
        self.timer.timeout.connect(self.index)
        code.changed.connect(self.edited)
        code.cursor_moved.connect(self.moved)
        code.save_requested.connect(page.save)
        code.close_requested.connect(lambda force: self.action.emit("close", force))

    def select_tab(self, index):
        if index >= 0 and not self.opening:
            self.action.emit("source", self.tabs.tabData(index))

    def files(self, paths, selected):
        """The active graph and the selected function are separate, editable files."""
        self.opening = True
        try:
            tabs = self.tabs
            while tabs.count() > len(paths):
                tabs.removeTab(tabs.count() - 1)
            for i, path in enumerate(paths):
                doc = self.page.docs.get(path)
                title = ("● " if doc and doc.dirty else "") + path.name
                if i == tabs.count():
                    tabs.addTab(title)
                else:
                    tabs.setTabText(i, title)
                tabs.setTabData(i, path)
                tabs.setTabToolTip(i, str(path))
            tabs.setCurrentIndex(paths.index(selected))
        finally:
            self.opening = False

    def toggle_vim(self):
        self.code.services.wants_vim = self.vim.isChecked()
        self.code.set_vim(self.vim.isChecked())
        self.code.setFocus()

    def show_doc(self, document):
        self.opening = True
        try:
            lang = {".py": "python", ".md": "markdown", ".json": "json"}.get(document.path.suffix, "text")
            self.doc = document
            cursor = document.cursor
            if cursor == (0, 0) and document.python and not document.graph:
                match = re.search(r"^(?:async )?def (?:process|transform)\s*\(", document.source, re.M)
                if match and document.source.count("\n", 0, match.start()) > 6:
                    cursor = document.cursor = (document.source.count("\n", 0, match.start()), 0)
            self.code.open(document.source, lang, document.path.name, read_only=document.readonly, wrap=True)
            if document.dirty:
                self.code.mark_saved(document.original)
            if cursor != (0, 0):
                self.code.go_to(*cursor)
                self.code.read(lambda _: self.reveal(document, cursor))
            self.index()
        finally:
            self.opening = False

    def show_binding(self, name):
        """A graph binding is one top-level assignment, even if its call spans lines."""
        doc = self.doc
        for line, content in enumerate(doc.source.splitlines()):
            if content.partition("=")[0].rstrip() == name:
                doc.cursor = cursor = (line, 0)
                self.code.go_to(*cursor)
                self.code.read(lambda _: self.reveal(doc, cursor))
                break

    def edited(self):
        if self.opening or not self.doc or self.doc.readonly:
            return
        self.timer.start()
        self.action.emit("changed", None)

    def index(self):
        text = self.code.text() if self.doc.python else ""
        self.calls = ref.calls(text)
        self.paths = references(text)
        self.model.setVisible(bool(self.calls) and not self.doc.readonly)
        if len(self.calls) == 1:
            call = self.calls[0]
            name = call.options["model"]
            role = "Decisions" if call.operation == "score" else "Model"
            self.model.setText(f"{role} · {name}…" if len(name) < 24 else f"{role}…")
            self.model.setToolTip(f"Edit {call.options['provider']} / {name} on line {call.line}")
        else:
            self.model.setText("Models…")
            self.model.setToolTip("Choose a model call to edit.")

    def reveal(self, document, cursor):
        if self.doc is document and not self.page.departed:
            view = self.code.surface.view
            if view.count_page() < len(document.source.splitlines()):
                view.put_on_top(view.find_row(max(0, cursor[0] - 1), 0))

    def moved(self, row, col):
        if self.doc and not self.opening:
            self.doc.cursor = (row, col)

    def definition(self):
        row, col = self.doc.cursor
        lines = self.code.text().splitlines()
        if row < len(lines):
            for item in re.finditer(r"\w+", lines[row]):
                if item.start() <= col <= item.end() and item[0] in ref.ENTRIES:
                    self.action.emit("definition", item[0])
                    return
        self.page.sidebar.tab(1)
        self.page.shell.notify("Place the cursor on an imported GRUVE function, or choose one in Reference.")

    def options(self):
        self.index()
        menu = QMenu(self)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        if self.doc.python:
            menu.addAction("Go to definition     F12").triggered.connect(self.definition)
        if not self.doc.readonly:
            menu.addAction("Insert dictation     Ctrl+Shift+I").triggered.connect(self.insert)
        if self.doc.path.is_relative_to(self.page.root):
            menu.addAction("Show uses").triggered.connect(lambda: self.action.emit("uses", self.doc.path))
            if self.paths:
                linked = menu.addMenu("Open linked file")
                for item in dict.fromkeys(p.path for p in self.paths):
                    linked.addAction(item).triggered.connect(
                        lambda _, path=item: self.action.emit("source", self.doc.path.parent / path))
        menu.addAction("Find file     Ctrl+K").triggered.connect(self.page.find)
        menu.popup(self.more.mapToGlobal(self.more.rect().bottomLeft()))

    def eventFilter(self, watched, event):
        if event.type() == QEvent.MouseButtonDblClick and self.doc and self.doc.python and not self.doc.readonly:
            cursor = self.code.surface.cursorForPosition(event.position().toPoint())
            text = self.code.text()
            hit = ref.at_cursor(text, cursor.blockNumber(), cursor.positionInBlock())
            if hit:
                self.modify(text, hit)
                return True
        return super().eventFilter(watched, event)

    def choose_model(self):
        def read(text):
            if text is None:
                return
            calls = ref.calls(text)
            if not calls:
                self.index()
                return
            current = ref.at_cursor(text, *self.doc.cursor)
            if current or len(calls) == 1:
                self.modify(text, current or calls[0])
                return
            menu = QMenu(self)
            menu.setAttribute(Qt.WA_DeleteOnClose)
            for call in calls:
                title = f"Line {call.line}   ·   {call.options['model']}"
                menu.addAction(title).triggered.connect(lambda _, item=call: self.modify(text, item))
            menu.popup(self.model.mapToGlobal(self.model.rect().bottomLeft()))
        self.code.read(read)

    def modify(self, text, call):
        dialog = ref.ModelDialog(self, call)
        if dialog.exec() == QDialog.Accepted:
            try:
                if text != self.code.text():
                    raise ValueError("The source changed while the form was open. Try again.")
                settings = dialog.options()
                if not settings.get("model"):
                    raise ValueError("Enter a model name.")
                self.code.replace_all(call.rewrite(text, settings))
            except ValueError as error:
                self.page.shell.warn(str(error))
        dialog.deleteLater()
        self.code.setFocus()
