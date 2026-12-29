"""File and graph commands shared by keyboard, menus and direct manipulation."""
from __future__ import annotations

import os
from pathlib import Path

from PySide6.QtCore import QFile, Qt
from PySide6.QtWidgets import QInputDialog, QMenu, QMessageBox

from ...post import library, studio, syntax
from ...post.diagram import Wire
from ...post.files import checked, describe
from ...shape.filters import source_files
from . import graph_reference
from .theme import GOLD


def desktop_trash(path):
    file = QFile(str(path))
    if not file.moveToTrash():
        raise ValueError(f"Cannot move {path.name} to Trash. {file.errorString()}")


class Actions:
    @staticmethod
    def popup(menu, button):
        menu.setAttribute(Qt.WA_DeleteOnClose)
        menu.popup(button.mapToGlobal(button.rect().bottomLeft()))

    def file_action(self, action, data):
        self.flush(lambda: self.files(action, data))

    def files(self, action, data):
        if action == "browse":
            self.browse(data)
        elif action == "open":
            self.open_path(data)
        elif action == "source":
            self.display_selection(Path(os.path.abspath(data)))
        elif action == "make":
            self.create_processor(use=data)
        elif action == "definition":
            path, row = graph_reference.definition(data)
            if path not in self.docs:
                self.docs[path] = studio.Document(path, path.read_text(), None, readonly=True)
            doc = self.docs[path]
            doc.cursor = (row, 0)
            self.visit(doc)
        elif action == "example":
            demo = data or "reading-card"
            self.open_path(studio.EXAMPLES / (demo + ".post.py"))
            current = self.bench.input.toPlainText()
            if not current or current in (pair[1] for pair in studio.DEMOS.values()):
                self.bench.load(studio.DEMOS[demo][1])
            self.test.setChecked(True)
            self.toggle()
        elif action == "refresh":
            self.reload_unchanged()
            self.refresh()
            self.shell.notify("Reloaded saved files. Drafts are still open.")
        elif action == "new":
            self.new_document(data)
        elif action == "new-here":
            self.create_processor(folder=data)
        elif action == "attach":
            if not self.last_graph or self.last_graph.readonly or self.last_graph.path == data:
                raise ValueError("Choose a graph to add this file to.")
            if self.doc is not self.last_graph:
                self.visit(self.last_graph)
            self.attach(data)
        elif action == "uses":
            self.show_uses(data)
        elif action == "copy":
            self.write_copy(self.docs.get(data) or studio.open_file(self.root, data))
        elif action == "trash":
            self.trash(data)
        elif action in ("move", "rename", "choose-folder"):
            self.move_entry(action, data)

    def browse(self, path):
        """A click follows the current graph. Open file and Enter open a separate document."""
        if self.editing():
            if path in self.source_paths:
                if self.mode == "graph":
                    self.layout_mode("split")
                self.display_selection(path)
                return
            if self.doc.graph and not self.drawing_error:
                for node in self.canvas.diagram.boxes:
                    if node.path and Path(os.path.abspath(self.doc.path.parent / node.path)) == path:
                        self.canvas.scene().clearSelection()
                        block = self.canvas.blocks[node.name]
                        block.setSelected(True)
                        # The card already includes padding. Qt's default margins pan
                        # other branches out of a short, fully fitted graph.
                        self.canvas.ensureVisible(block, 0, 0)
                        self.follow.stop()
                        if self.mode == "graph":
                            self.layout_mode("split")
                        self.display_selection(path)
                        return
        self.open_path(path)
        if self.doc and self.doc.graph and self.doc.path == path:
            self.display_selection(path)

    def open_path(self, path):
        path = Path(os.path.abspath(path))
        example = path.is_relative_to(studio.EXAMPLES)
        if path in self.docs:
            doc = self.docs[path]
            if doc.outdated:
                self.docs.pop(path)
            else:
                self.visit(doc)
                return
        root = studio.EXAMPLES if example else self.root
        path = checked(root, path)
        if path.is_dir():
            if item := self.sidebar.tree.items.get(path):
                item.setExpanded(True)
            return
        self.visit(self.buffer(path))

    def reload_unchanged(self):
        doc = self.doc
        self.docs = {path: item for path, item in self.docs.items() if item.dirty or item.pending}
        if doc is None:
            return
        if doc.path in self.docs:
            self.render()
        elif doc.path.exists():
            self.open_path(doc.path)
        else:
            self.open_processor(self.active)

    def show_uses(self, file):
        paths = library.uses(self.root, file)
        lines = [str(p.relative_to(self.root)) for p in paths]
        body = "\n".join(lines) if lines else "No direct links in saved Python files."
        dialog = QMessageBox(self)
        dialog.setWindowTitle("GRUVE · Uses")
        dialog.setTextFormat(Qt.PlainText)
        dialog.setText(f"{file.name}   ·   {len(lines)} direct uses")
        dialog.setInformativeText(body + "\n\nDynamic paths and automatic folder steps are not counted.")
        dialog.exec()

    def trash(self, entry):
        if any(doc.dirty for doc in self.docs.values()):
            raise ValueError("Save open drafts before moving anything to Trash.")
        path = entry.path
        details = ("Only presets/" + str(path.relative_to(self.root)) + " will move. "
                   "Restore it from your file manager’s Trash. Check any custom Python paths first.")
        if not self.confirm(f"Move {path.name} to Trash?", details):
            return
        home = self.home
        self.busy = True
        self.source.code.setEnabled(False)
        self.page.setEnabled(False)

        def done(_):
            self.docs.pop(path, None)
            if self.last_graph and self.last_graph.path == path:
                self.last_graph = None
            self.trail = [p for p in self.trail if p != path]
            if self.doc and self.doc.path == path:
                self.doc = None
                if home.preset():
                    self.open_processor(home.preset())
                else:
                    self.create_processor()
            self.session.saved.emit()
            self.shell.notify(f"Moved {path.name} to Trash")

        self.run(lambda: library.trash(home, entry, desktop_trash), done, finally_=self.finished,
                 change="Move file to Trash", finish_on_close=True)

    def move_entry(self, action, data):
        if any(doc.dirty for doc in self.docs.values()):
            raise ValueError("Save the open drafts before moving files and updating their links.")
        if action == "rename":
            entry = self.sidebar.tree.items[data].entry
            name, ok = QInputDialog.getText(self, "Rename", "New name", text=data.name)
            if not ok or name == data.name:
                return
            target = library.destination(self.root, data.parent, name)
            changes = [(data, target, entry.stamp)]
        else:
            if action == "move":
                selected, folder = data
            else:
                selected = data if isinstance(data, tuple) else (self.sidebar.tree.items[data].entry,)
                folder = None
            # A selected folder carries all of its children, even if Shift also selected them.
            parents = {e.path for e in selected if e.folder}
            selected = [e for e in selected if parents.isdisjoint(e.path.parents)]
            if folder is None:
                folders = [self.root] + [e.path for e in self.items if e.folder and e.path not in parents
                                         and parents.isdisjoint(e.path.parents)]
                titles = ["presets" if p == self.root else "presets/" + str(p.relative_to(self.root)) for p in folders]
                choice, ok = QInputDialog.getItem(self, "Move files", "Destination folder", titles, editable=False)
                if not ok:
                    return
                folder = folders[titles.index(choice)]
            changes = [(e.path, folder / e.path.name, e.stamp) for e in selected if e.path.parent != folder]
        if not changes:
            return
        previous, target, _ = changes[0]
        label = previous.name if len(changes) == 1 else f"{len(changes)} items"
        location = target if len(changes) == 1 else target.parent
        body = (f"Move {label} to {location.relative_to(self.root.parent)}?\n\n"
                "Links in node() and prompt() update together. Check paths built by custom Python.")
        if any(stamp[2] & 0o111 and not src.is_dir() and not src.name.endswith(".post.py")
               for src, _, stamp in changes):
            body += "\nMoving an executable can change what its folder runs."
        if not self.confirm("Move " + label, body):
            return
        home = self.home
        paths = {old: new for old, new, _ in changes}
        self.busy = True
        self.source.code.setEnabled(False)
        self.page.setEnabled(False)

        def done(count):
            self.active = home.preset()
            doc = self.doc
            self.docs.clear()
            self.trail.clear()
            self.doc = self.last_graph = None
            self.sidebar.search.clear()
            self.refresh()
            if doc is None:
                self.create_processor()
            elif doc.path.is_relative_to(self.root):
                self.open_path(library.translated(doc.path, paths))
            else:
                self.open_processor(self.active)
            self.sidebar.reveal(target)
            self.session.saved.emit()
            self.shell.notify(f"Moved {label}   ·   Updated {count} linked file{'s' if count != 1 else ''}")

        self.run(lambda: library.move_many(home, changes), lambda count: self.safe(lambda: done(count)),
                 finally_=self.finished, finish_on_close=True)

    def create_processor(self, *, use=None, folder=None):
        if use and (item := self.docs.get(use)) and item.dirty:
            raise ValueError(f"Save {use.name} before making a post-processor from it.")
        self.book.setCurrentWidget(self.creator)
        self.sidebar.create.hide()
        self.creator.begin(folder or self.root, use)
        self.initial = self.creator.name

    def cancel_create(self):
        if self.doc:
            self.book.setCurrentWidget(self.desk)
            self.sidebar.create.show()
            self.layout_mode(self.mode)
            self.initial.setFocus()
        else:
            self.shell.back()

    def new_document(self, kind, *, add_to=None, origin=None, point=None):
        if kind == "graph":
            self.create_processor()
            return
        path = self.sidebar.path()
        parent = self.root if path is None else path if path.is_dir() else path.parent
        if add_to:
            parent = add_to.path.parent
            if origin is None:
                studio.insertion_point(self.canvas.diagram, add_to.focus)
        title, base, ext, source = {
            "folder": ("Folder", "functions", "", ""),
            "prompt": ("Prompt", "instructions", ".md", "Describe the task here.\n"),
            "function": ("Python function", "format_text", ".py", studio.NEW_FUNCTION),
            "model": ("Generation function", "rewrite", ".py", studio.NEW_MODEL),
            "score": ("Decision function", "classify", ".py", studio.NEW_SCORE),
        }[kind]
        proposed = studio.unique(parent, base, ext).name
        where = parent.relative_to(self.root.parent)
        name, ok = QInputDialog.getText(self, "New " + title.lower(), f"{title} in {where}",
                                        text=proposed)
        if not ok:
            return
        if ext and not name.endswith(ext):
            name = name.removesuffix(".py") + ext
        target = library.destination(self.root, parent, name)
        if kind == "folder":
            library.mkdir(self.home, parent, name)
        else:
            if name.endswith(".post.py"):
                raise ValueError("Use a .py filename for a function.")
            if add_to:
                self.attach(target, origin, point, create=source)
            else:
                library.save(self.home, target, source, None)
        self.refresh()
        self.sidebar.reveal(target)
        if not add_to and kind != "folder":
            self.open_path(target)
        self.session.saved.emit()
        self.shell.notify("Created " + name)

    def save(self):
        if not self.editing():
            if self.creating():
                self.creator.submit()
            return
        def write():
            doc = self.doc
            if doc.path.is_relative_to(studio.EXAMPLES):
                self.copy_example()
            elif doc.pending:
                self.write_copy(doc)
            elif any(item.dirty for item in studio.related(self.root, doc, self.docs)):
                self.write(doc)
            else:
                self.shell.notify("No unsaved changes")
        self.flush(write)

    def save_as(self):
        if self.editing():
            self.flush(lambda: self.write_copy(self.doc))

    def copy_example(self):
        root = self.root
        demo = self.doc.path.relative_to(studio.EXAMPLES).parts[0].removesuffix(".post.py")
        title = studio.unique(root, demo, ".post.py").name.removesuffix(".post.py")
        name, ok = QInputDialog.getText(self, "Copy example", "Name for the graph and its functions folder",
                                        text=title)
        if ok:
            target = studio.example_copy(self.home, name, demo)
            self.refresh()
            self.open_path(target)
            self.session.saved.emit()
            self.shell.notify("Copied the graph and its files. Apply when you want to use it.")

    def write_copy(self, doc):
        if doc.path.is_relative_to(studio.EXAMPLES):
            self.copy_example()
            return
        if doc.readonly:
            raise ValueError("Create a Python function or prompt first.")
        parent = doc.path.parent
        ext = ".post.py" if doc.path.name.endswith(".post.py") else doc.path.suffix
        base = doc.path.name.removesuffix(ext)
        proposed = doc.path if doc.pending else studio.unique(parent, base + "-copy", ext)
        label = "New graph name" if ext == ".post.py" else "File name"
        name, ok = QInputDialog.getText(self, "Save a copy", label, text=proposed.name)
        if not ok:
            return
        if ext and not name.endswith(ext):
            name = name.removesuffix(".py") + ext
        target = library.destination(self.root, parent, name)
        if target != doc.path and target in self.docs:
            raise ValueError("That name is already open as a draft.")
        new = studio.Document(target, doc.source, None, positions=dict(doc.positions))
        self.write(new, previous=doc)

    def write(self, doc, *, previous=None):
        group = studio.related(self.root, doc, self.docs)
        if previous and len(group) > 1:
            raise ValueError("A copy shares the linked files. Save or duplicate their edits first.")
        changes = {d.path: (d.source, d.stamp) for d in group if d.dirty or d.pending}
        if not changes:
            return
        for item in group:
            if not item.path.name.endswith(".post.py"):
                continue
            if item.graph:
                syntax.read(item.source).diagram.validate(runnable=True)
            elif not studio.callable_source(item.source):
                raise ValueError("A post-processor needs a graph or a process(value) function.")
            if item.path.parent == self.root and not source_files.python_header(item.source.partition("\n")[0]):
                raise ValueError("Keep a Python shebang on the first line of a selectable graph.")
        home, root = self.home, self.root
        self.busy = True
        self.status()
        self.source.code.setEnabled(False)
        self.page.setEnabled(False)

        entry = doc.path if doc.path.name.endswith(".post.py") else None

        def done(stamps):
            for item in group:
                if item.path in stamps:
                    item.stamp, item.original = stamps[item.path], changes[item.path][0]
                    if self.source.doc is item:
                        self.source.code.mark_saved(item.original)
            if previous:
                if previous.pending:
                    self.docs.pop(previous.path, None)
                    if previous is self.doc:
                        self.doc = None
                doc.owner = studio.owner_of(root, doc.path)
                self.visit(doc)
            if doc.graph:
                self.store_layout(doc)
            self.source.files(self.source_paths, self.source.doc.path)
            self.session.saved.emit()
            self.shell.notify("Saved " + ", ".join(p.name for p in changes))

        self.run(lambda: library.save_many(home, changes, entry=entry), done, finally_=self.finished,
                 change="Save post-processor", finish_on_close=True)

    def finished(self):
        self.busy = False
        self.source.code.setEnabled(True)
        self.page.setEnabled(True)
        self.status()
        self.elide()

    def apply(self):
        def choose():
            if any(d.dirty for d in studio.related(self.root, self.doc, self.docs)):
                raise ValueError("Save changes before applying.")
            name = self.doc.owner
            if not name or studio.direct_file(self.root, name) != self.doc.path:
                raise ValueError("This selection changed. Refresh the files before applying.")
            self.apply_named(name)
        self.flush(choose)

    def document_menu(self):
        menu = QMenu(self)
        menu.addAction("Save a copy of " + self.doc.path.name + "…").triggered.connect(self.save_as)
        menu.addAction("Reload " + self.source.doc.path.name).triggered.connect(self.reload_file)
        if self.doc.owner and not self.doc.path.name.endswith(".post.py"):
            steps = menu.addAction("Edit recording steps…")
            steps.setEnabled(not self.related_draft)
            steps.triggered.connect(lambda: self.edit_named(self.doc.owner))
        self.popup(menu, self.file_menu)

    def reload_file(self):
        def restore():
            d = self.source.doc
            if d.pending and d is not self.doc:
                raise ValueError("This file exists in your draft only. Remove its node or save the graph first.")
            if d.dirty and not self.confirm("Discard unsaved changes to " + d.name + "?", "Reopen the saved file."):
                return
            if d is not self.doc:
                root = studio.EXAMPLES if d.path.is_relative_to(studio.EXAMPLES) else self.root
                fresh = studio.open_file(root, d.path, readonly=d.readonly)
                fresh.owner = d.owner
                self.docs[d.path] = fresh
                self.bench.reset()
                self.display_selection(d.path)
                return
            self.docs.pop(d.path, None)
            self.doc = None
            if d.pending:
                self.open_processor(None)
            elif d.path.is_relative_to(self.root) or d.path.is_relative_to(studio.EXAMPLES):
                self.open_path(d.path)
            else:
                self.visit(d)
        self.flush(restore)

    def source_action(self, operation, data):
        if self.opening:
            return
        if operation == "changed":
            self.sync_editor(self.source.code.text())
        elif operation == "close":
            if data:
                self.reload_file()
            elif self.trail:
                self.previous()
            else:
                self.shell.back()
        else:
            self.file_action(operation, data)

    def definition(self):
        if not self.editing():
            return
        if self.doc.graph and self.canvas.hasFocus():
            self.diagram_action("open", self.canvas.selected_key())
        else:
            self.source.definition()

    def insert(self, text):
        if self.source.isHidden() or self.source.doc.readonly:
            self.shell.notify("Open an editable source file to insert a snippet.", GOLD)
            return
        self.source.code.setFocus()
        self.source.code.insert(text, lambda ok: None if ok else self.shell.warn("Place the cursor in Insert mode."))

    def diagram_action(self, op, data):
        if self.busy:
            return
        if op == "menu":
            self.safe(lambda: self.context_menu(*data))
            return
        if self.drawing_error:
            self.shell.warn(self.drawing_error)
            return
        diagram = self.canvas.diagram

        def run():
            if diagram is not self.canvas.diagram or self.drawing_error:
                self.shell.warn("The wiring changed. Try that action again.")
                return
            self.action(op, data)
        self.flush(run)

    def action(self, op, data):
        d = self.doc
        diagram = self.canvas.diagram
        if not d.graph:
            if op == "open":
                self.layout_mode("source")
            return
        if op == "pick":
            self.canvas.show_diagram(diagram, d.positions, data, fit=False)
            self.refresh_receipts()
            return
        if op in ("open", "uses", "trial"):
            if isinstance(data, tuple):
                if not d.readonly:
                    self.inputs.rename_port()
                return
            if not data:
                return
            b = diagram.names[data]
            if not b.path:
                self.display_selection(d.path)
                self.layout_mode("source")
                return
            path = self.node_path(b)
            if op == "uses":
                self.show_uses(path)
            elif op == "trial":
                item = self.docs.get(path) or studio.open_file(
                    studio.EXAMPLES if d.readonly else self.root, path, readonly=d.readonly)
                self.test.setChecked(True)
                self.toggle()
                self.try_doc(item)
            elif b.path.endswith(".post.py"):
                self.open_path(path)
            else:
                self.display_selection(path)
                if self.mode == "graph":
                    self.layout_mode("split")
                self.source.code.setFocus()
            return
        if d.readonly:
            raise ValueError("Use Make a copy to change this example.")
        if op == "add":
            self.add_menu(*data)
        elif op == "drop":
            self.attach(Path(data[0]), point=data[1])
        elif op == "connect":
            origin, target = data
            wires = (*diagram.names[target].wires, Wire(origin))
            self.modify(diagram.with_wires(target, wires), (target, len(wires)-1))
        elif op == "modify":
            self.modify(*data)
        elif op == "rewire":
            key, wires = data
            self.modify(diagram.with_wires(key[0], wires), key)
        elif op == "remove" and data:
            if isinstance(data, tuple):
                name, idx = data
                self.modify(diagram.with_wires(name, [w for i, w in enumerate(diagram.names[name].wires) if i != idx]),
                            name)
            else:
                self.modify(studio.remove_node(diagram, data), None)
        elif op == "rename":
            name, ok = QInputDialog.getText(self, "Rename binding", "Python name", text=data)
            if ok:
                positions = dict(d.positions)
                if data in positions:
                    positions[name] = positions.pop(data)
                self.modify(diagram.rename(data, name), name, positions)

    def node_path(self, b):
        root = studio.EXAMPLES if self.doc.path.is_relative_to(studio.EXAMPLES) else self.root
        path = Path(os.path.abspath(self.doc.path.parent / b.path))
        return checked(root, path, exists=not (path in self.docs and self.docs[path].pending))

    def modify(self, diagram, key, positions=None, *, new_file=None):
        doc = self.doc
        if doc.readonly or self.busy:
            return
        rewrite = syntax.read(doc.source).write(diagram)
        syntax.read(rewrite)
        if new_file:
            # A declined insertion must leave neither an unused file nor an
            # unsaved call to a function we failed to create.
            path, code = new_file
            library.save(self.home, path, code, None)
        doc.edit(rewrite, focus=key, positions=positions)
        self.bench.reset()
        self.canvas.show_diagram(diagram, doc.positions, key, fit=not bool(doc.positions))
        self.follow.stop()
        self.display_selection()
        self.status()

    def attach(self, path, origin=None, point=None, *, paste=False, create=None):
        d = self.doc
        if d.readonly:
            raise ValueError("Make a copy to edit this graph.")
        if not d.graph or self.drawing_error:
            raise ValueError("Open a graph before attaching a function.")
        diagram = self.canvas.diagram
        if paste:
            origin = origin or d.focus or next(b.name for b in diagram.boxes if b.kind == "source")
            if isinstance(origin, tuple) or diagram.names[origin].kind == "paste":
                raise ValueError("Choose the function whose output you want to paste.")
            updated, key = diagram.add(origin=origin, kind="paste")
        else:
            file = checked(self.root, path, exists=create is None)
            if file == d.path:
                raise ValueError("A graph cannot call itself.")
            content = self.buffer(file).source if create is None else create
            if file.suffix != ".py" or not studio.callable_source(content):
                raise ValueError("Choose a graph or a file with process(value) or transform(text).")
            relative = os.path.relpath(file, d.path.parent)
            # Drawing from a socket creates a branch. The Add button inserts
            # into the route to Paste so that editing a simple chain stays easy.
            if origin is not None:
                updated, key = diagram.add(relative, origin)
            else:
                updated, key = studio.insert(diagram, relative, d.focus)
        positions = self.canvas.placement(updated, key, point) if point is not None or d.positions else {}
        self.modify(updated, key, positions, new_file=(path, create) if create is not None else None)
        if positions:
            self.canvas.ensureVisible(self.canvas.blocks[key], 0, 0)

    def is_node(self, entry):
        if entry.kind not in ("Python", "Post-processor"):
            return False
        if doc := self.docs.get(entry.path):
            return studio.callable_source(doc.source)
        try:
            describe(entry.path, entry.stamp)
        except (OSError, ValueError, RecursionError):
            return False
        return True

    def populate_nodes(self, menu, origin=None, point=None, *, insert_label=None):
        if origin is None:
            key = self.doc.focus
            try:
                studio.insertion_point(self.canvas.diagram, key)
            except ValueError:
                menu.addAction("Select a wire to insert a node").setEnabled(False)
                if not insert_label and key:
                    self.populate_nodes(menu.addMenu("Add branch"), key, point)
                return
            if insert_label:
                menu = menu.addMenu(insert_label)
        for label, kind in (("New Python function…", "function"), ("Generate text…", "model"),
                            ("Score a decision…", "score")):
            menu.addAction(label).triggered.connect(
                lambda _, mode=kind: self.flush(
                    lambda: self.new_document(mode, add_to=self.doc, origin=origin, point=point)))
        if not any(b.kind == "paste" for b in self.canvas.diagram.boxes):
            menu.addAction("Paste in order").triggered.connect(
                lambda: self.flush(lambda: self.attach(None, origin, point, paste=True)))
        menu.addSeparator()
        for entry in self.items:
            path = entry.path
            if path == self.doc.path or not self.is_node(entry):
                continue
            title = str(path.relative_to(self.root))
            menu.addAction(title).triggered.connect(
                lambda _, file=path: self.flush(lambda: self.attach(file, origin, point)))

    def add_menu(self, origin=None, point=None):
        menu = QMenu(self)
        self.populate_nodes(menu, origin, point)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        if point is not None:
            menu.popup(self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(point)))
        else:
            menu.popup(self.add.mapToGlobal(self.add.rect().bottomLeft()))

    def context_menu(self, key, point):
        menu = QMenu(self)
        d = self.doc
        if not d.graph:
            menu.addAction("Edit source").triggered.connect(lambda: self.layout_mode("source"))
            if self.callable:
                menu.addAction("Make graph…").triggered.connect(lambda: self.file_action("make", d.path))
        elif key is None:
            if not d.readonly:
                self.populate_nodes(menu, point=point)
                menu.addSeparator()
            menu.addAction("Fit graph").triggered.connect(self.canvas.fit)
            menu.addAction("Arrange nodes").triggered.connect(self.arrange_nodes)
        else:
            if not d.readonly:
                edge = isinstance(key, tuple)
                target = self.canvas.diagram.names[key[0] if edge else key]
                mode = "Insert on wire" if edge else "Insert before paste" if target.kind == "paste" else "Insert after"
                self.populate_nodes(menu, insert_label=mode)
                if not edge:
                    label = "Continue from paste" if target.kind == "paste" else "Add branch"
                    self.populate_nodes(menu.addMenu(label), key)
                menu.addSeparator()
            self.inputs.populate(menu)
        if d.readonly:
            menu.addAction("Make a copy…").triggered.connect(self.save)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        if point is None:
            menu.popup(self.inputs.more.mapToGlobal(self.inputs.more.rect().bottomLeft()))
        else:
            menu.popup(self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(point)))
