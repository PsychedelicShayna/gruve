"""The code pane: one tab per file of the open post-processor, the editor, and its status line."""
import re

from PySide6.QtCore import QEvent, Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFont, QTextCharFormat, QTextCursor, QTextFormat
from PySide6.QtWidgets import QApplication, QDialog, QFrame, QLabel, QMenu, QTabBar, QTextBrowser

from ..editor import CodeEditor
from ...post.files import references
from . import graph_reference as ref
from .insertion import bind_insert
from .script_editor import services
from ...post.files import is_graph
from .theme import FACE, GLYPHS, GOLD, MINT, MUTED, SKY, VIOLET, Button, box, font, glyph_icon

LINK = """
QPushButton { background:#222d3b; border:1px solid #33425a; border-radius:5px; padding:0 8px; color:#c9d6ff; }
QPushButton:hover { background:#2b394b; color:#edf4ff; }
QPushButton:focus { border-color:#b8caff; }
"""
PAGE = """
QTextBrowser { background:#111822; border:0; border-radius:0; padding:14px 22px; color:#dfe6f1; }
"""


def file_icon(path, *, readonly=False):
    """The same picture for one file in the tree, on its tab and in a menu."""
    if readonly:
        return glyph_icon("lock", MUTED, 16)
    if is_graph(path):
        return glyph_icon("graph", VIOLET, 16)
    if path.suffix == ".py":
        return glyph_icon("function", SKY, 16)
    if path.suffix in (".md", ".txt"):
        return glyph_icon("prompt", MINT, 16)
    return glyph_icon("file", MUTED, 16)


class Source(QFrame):
    action = Signal(str, object)

    def __init__(self, page):
        super().__init__()
        self.page = page
        self.doc = None
        self.opening = False
        self.setObjectName("code")
        self.setStyleSheet("QFrame#code {background:#19212d; border:0;}")
        self.tabs = QTabBar()
        self.tabs.setAccessibleName("Files of this post-processor")
        self.tabs.setFont(font(13))
        self.tabs.setElideMode(Qt.ElideNone)  # A name is shown whole. Tabs that do not fit scroll instead.
        self.tabs.setExpanding(False)
        self.tabs.setUsesScrollButtons(True)
        self.tabs.setDrawBase(False)
        self.tabs.setContextMenuPolicy(Qt.CustomContextMenu)
        self.tabs.customContextMenuRequested.connect(self.tab_menu)
        self.tight = None
        self.pad_tabs(False)
        self.tabs.currentChanged.connect(self.select_tab)
        shared = services(page.shell)
        self.code = code = CodeEditor(shared, vim=getattr(shared, "wants_vim", True))
        code.surface.setAccessibleName("Post-processor source")
        code.surface.viewport().installEventFilter(self)
        face = QFont(code.surface.font())
        face.setFamily(FACE)
        code.surface.set_font(face)
        # The model and the Vim switch describe this buffer, so they sit in its status line.
        self.model = Button("", self.choose_model, name="Edit model arguments")
        self.model.setStyleSheet(LINK)
        self.locked = Button("READ-ONLY", name="This file cannot be edited")
        self.locked.setEnabled(False)
        self.locked.setStyleSheet("QPushButton, QPushButton:disabled {background:transparent; border:0; color:#ffda80;}")
        # The words say the state, so it does not depend on telling two colours apart.
        self.vim = Button("", self.toggle_vim, name="Vim keys")
        self.vim.setCheckable(True)
        self.vim.setToolTip("Switch Vim keys on or off for this window")
        self.vim.setStyleSheet(LINK + "QPushButton:checked { color:#93eacc; background:#1e3b3b; border-color:#3d7a6c; }")
        self.vim.setChecked(code.wants_vim)
        self.vim.setText("Vim on" if code.wants_vim else "Vim off")
        strip = code.strip.layout()
        # The strip is: mode, message, pending keys, problems, position. Ours go at the right end.
        for widget in (self.locked, self.model, self.vim):
            widget.setFocusPolicy(Qt.TabFocus)
            strip.addWidget(widget)
        for widget in (self.model, self.vim):
            widget.setFixedHeight(24)
        code.strip.setMinimumHeight(30)
        # A guide is read, not edited, so it is shown as a page and not as its Markdown source.
        self.reader = QTextBrowser()
        self.reader.setAccessibleName("Guide")
        self.reader.setOpenExternalLinks(False)
        self.reader.setFont(font(14))
        self.reader.setStyleSheet(PAGE)
        self.reader.document().setDefaultStyleSheet(
            "h1 {font-size:20px; color:#edeff6;} h2 {font-size:16px; color:#edeff6;} h3 {font-size:14px; color:#edeff6;}"
            "code, pre {color:#b8caff;} a {color:#82e6c1;}")
        self.reader.hide()
        self.insert = bind_insert(page, code, lambda: self.doc and (self.doc.path, self.doc.stamp))
        code.font_size_changed.connect(self.size_chips)
        self.size_chips()
        column = box(self, vertical=True, gap=0, margin=1)
        column.addWidget(self.tabs)
        self.under = rule = QFrame()
        rule.setFixedHeight(1)
        rule.setStyleSheet("background:#303e51;")
        column.addWidget(rule)
        column.addWidget(code, 1)
        column.addWidget(self.reader, 1)
        self.timer = QTimer(self, interval=160, singleShot=True)
        self.timer.timeout.connect(self.index)
        code.changed.connect(self.edited)
        code.cursor_moved.connect(self.moved)
        code.save_requested.connect(page.save)
        code.close_requested.connect(lambda force: self.action.emit("close", force))

    def pad_tabs(self, tight):
        """In a narrow pane the tabs give up padding before any name is cut or scrolled away."""
        if tight == self.tight:
            return
        self.tight = tight
        self.tabs.setStyleSheet("""
            QTabBar { background:transparent; }
            QTabBar::tab { color:#93a0b4; background:transparent; padding:0 %s; height:33px;
                           border:0; border-right:1px solid #2a3647; border-top:2px solid transparent; }
            QTabBar::tab:selected { color:#edeff6; background:#111822; border-top-color:#82e6c1; }
            QTabBar::tab:hover:!selected { color:#edf4ff; background:#212c3a; }
            QTabBar QToolButton { background:#19212d; border:0; padding:0; }
        """ % ("2px 0 7px" if tight else "6px 0 14px"))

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
                if i == tabs.count():
                    tabs.addTab(path.name)
                    # Every tab keeps room for the unsaved dot, so an edit never moves the tabs beside it.
                    dot = QLabel()
                    dot.setFixedSize(20, 12)  # The dot and the room that keeps it off the tab's edge.
                    dot.setAlignment(Qt.AlignLeft | Qt.AlignVCenter)
                    dot.setFont(font(8))
                    dot.setStyleSheet(f"background:transparent; color:{GOLD}")
                    tabs.setTabButton(i, QTabBar.RightSide, dot)
                else:
                    tabs.setTabText(i, path.name)
                changed = bool(doc and (doc.dirty or doc.pending) and not doc.readonly)
                tabs.tabButton(i, QTabBar.RightSide).setText(GLYPHS["dot"] if changed else "")
                tabs.setTabIcon(i, file_icon(path, readonly=bool(doc and doc.readonly)))
                tabs.setTabData(i, path)
                tabs.setTabToolTip(i, str(path) + ("   ·   unsaved" if changed else ""))
            tabs.setCurrentIndex(paths.index(selected))
        finally:
            self.opening = False

    def unsaved(self, index):
        """Whether a tab shows the unsaved dot."""
        return bool(self.tabs.tabButton(index, QTabBar.RightSide).text())

    def size_chips(self, *_):
        size = self.code.strip.place.font()
        for widget in (self.model, self.vim, self.locked):
            widget.setFont(size)

    def toggle_vim(self, *_):
        on = self.vim.isChecked()
        self.vim.setText("Vim on" if on else "Vim off")
        self.code.services.wants_vim = on
        self.code.set_vim(on)
        self.code.setFocus()

    def tab_menu(self, point):
        index = self.tabs.tabAt(point)
        if index >= 0:
            self.action.emit("tab-menu", (self.tabs.tabData(index), self.tabs.mapToGlobal(point)))

    def show_doc(self, document):
        self.opening = True
        try:
            lang = {".py": "python", ".md": "markdown", ".json": "json"}.get(document.path.suffix, "text")
            self.doc = document
            self.locked.setVisible(document.readonly)
            cursor = document.cursor
            if cursor == (0, 0) and document.python and not document.graph:
                match = re.search(r"^(?:async )?def (?:process|transform)\s*\(", document.source, re.M)
                if match and document.source.count("\n", 0, match.start()) > 6:
                    cursor = document.cursor = (document.source.count("\n", 0, match.start()), 0)
            page = document.readonly and document.path.suffix == ".md"
            self.reader.setVisible(page)
            self.code.setVisible(not page)
            # A page that is read has one name, in the header. A tab would only repeat it, with a second lock.
            self.tabs.setVisible(not page)
            self.under.setVisible(not page)
            if page:
                self.reader.setMarkdown(document.source)
                # Qt sets code in the system's fixed face. Everything in Studio is in one face.
                everything = QTextCursor(self.reader.document())
                everything.select(QTextCursor.Document)
                face = QTextCharFormat()
                face.setFontFamilies([FACE])
                everything.mergeCharFormat(face)
                block = self.reader.document().begin()
                while block.isValid():  # Markdown arrives without air around its headings.
                    shape = block.blockFormat()
                    level = shape.headingLevel()
                    code = shape.nonBreakableLines() or shape.hasProperty(QTextFormat.BlockCodeFence)
                    following = block.next()
                    if code:
                        # A sample is a darker panel with room around it, set apart from the prose and the
                        # list under it. Long lines wrap inside it instead of making the whole page scroll.
                        before = block.previous().blockFormat() if block.previous().isValid() else None
                        after = following.blockFormat() if following.isValid() else None
                        fenced = lambda f: f is not None and (
                            f.nonBreakableLines() or f.hasProperty(QTextFormat.BlockCodeFence))
                        shape.setBackground(QColor("#0b1119"))
                        shape.setNonBreakableLines(False)
                        shape.setLeftMargin(0)
                        shape.setTextIndent(12)
                        shape.setTopMargin(0 if fenced(before) else 12)
                        shape.setBottomMargin(0 if fenced(after) else 12)
                        tint = QTextCharFormat()
                        tint.setForeground(QColor("#b8caff"))
                        whole = QTextCursor(block)
                        whole.select(QTextCursor.BlockUnderCursor)
                        whole.mergeCharFormat(tint)
                    else:
                        shape.setTopMargin(18 if level > 1 else 0 if level else shape.topMargin())
                        shape.setBottomMargin(8 if level or not block.textList() else shape.bottomMargin())
                    QTextCursor(block).setBlockFormat(shape)
                    block = following
            # Opening a file closes the editor's find bar, which hands the keyboard to the editor. Showing
            # the code of a node that was clicked must not do that: Del and Ctrl+D still belong to the node.
            holder = QApplication.focusWidget()
            self.code.open(document.source, lang, document.path.name, read_only=document.readonly, wrap=True)
            if holder is not None and holder is not self.code and not self.code.isAncestorOf(holder):
                holder.setFocus()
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
        self.name_model()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.pad_tabs(self.width() < 700)
        if self.doc is not None and hasattr(self, "calls"):
            self.name_model()

    def name_model(self):
        """The model as a button that says what it changes. A narrow pane drops the provider, then the effort."""
        if len(self.calls) == 1:
            call = self.calls[0]
            options = call.options
            extra = [options[key] for key in ("effort", "tier") if options.get(key)]
            wide = self.width()
            words = options["model"]
            if wide >= 560 and extra:
                words += " · " + extra[0]
            if wide >= 700:
                words = f"{options['provider']} · {words}"
            # A chevron, as on every other control that opens a choice. Dots read as cut-off text.
            self.model.setText(f"{words}  {GLYPHS['down']}")
            role = "decision model" if call.operation == "score" else "model"
            self.model.setToolTip(f"Change the {role} on line {call.line}   ·   "
                                  + " · ".join([options["provider"], options["model"], *extra]))
        else:
            self.model.setText(f"{len(self.calls)} model calls  {GLYPHS['down']}")
            self.model.setToolTip("Choose a model call to change.")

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
        self.page.sidebar.tab("docs")
        self.page.shell.notify("Place the cursor on an imported GRUVE function, or choose one in Docs.")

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
            menu.popup(self.model.mapToGlobal(self.model.rect().topLeft()))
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
