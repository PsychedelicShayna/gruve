"""What Studio can do to files and graphs. Keyboard, menus and direct manipulation all end here."""
from __future__ import annotations

import os
from pathlib import Path

from PySide6.QtCore import QFile, QPointF, Qt
from PySide6.QtWidgets import QInputDialog, QMessageBox

from ...nodes import redraw
from ...post import author, library, signature, studio, syntax
from ...post.diagram import Wire
from ...post import files as post_files
from ...post.files import checked, describe, is_graph
from . import graph_menus as menus
from . import graph_reference
from .graph_canvas import DY
from .graph_new import Clone, Tidy
from .theme import GOLD

KINDS = {
    "prompt": ("prompt", "instructions", ".md", "Describe the task here.\n"),
    "function": ("Python function", "format_text", ".py", studio.NEW_FUNCTION),
    "model": ("model call", "rewrite", ".py", studio.NEW_MODEL),
    "score": ("decision score", "classify", ".py", studio.NEW_SCORE),
}


def desktop_trash(path):
    file = QFile(str(path))
    if not file.moveToTrash():
        raise ValueError(f"Cannot move {path.name} to Trash. {file.errorString()}")


class Actions:
    def popup(self, groups, where, *, above=False):
        """Every menu of this page opens here, inside the window."""
        if isinstance(groups, list):
            return menus.show(self, groups, where, above=above)
        menus.popup(groups, where, menus.frame_of(self), above=above)
        return groups

    # From the left column ----------------------------------------------------------------------

    def sidebar_action(self, action, data):
        if action == "menu":
            rows, where = data
            menu = None
            try:
                menu = self.popup(menus.tree(self, rows), where)
            except (OSError, ValueError) as error:
                self.shell.warn(str(error))
            if menu is None:
                self.sidebar.mark(None)
            else:  # The outlined row belongs to the open menu, and goes with it.
                menu.aboutToHide.connect(lambda: self.sidebar.mark(None))
        elif action == "new":
            self.new_processor()
        elif action == "node" and self.drawing_open():
            self.sidebar.tab("nodes")
            self.visual.palette_list.search.setFocus()
        elif action == "node":
            self.safe(self.node_menu)
        elif action == "tidy":
            self.flush(self.tidy)
        elif action == "move":
            self.flush(lambda: self.move_into(*data))
        else:
            self.file_action(action, data)

    def file_action(self, action, data):
        self.flush(lambda: self.files(action, data))

    def files(self, action, data):
        if action in ("browse", "open"):
            self.open_path(data)
        elif action == "definition":
            path, row = graph_reference.definition(data)
            if path not in self.docs:
                self.docs[path] = studio.Document(path, path.read_text(), None, readonly=True)
            doc = self.docs[path]
            doc.cursor = (row, 0)
            self.visit(doc)
        elif action == "uses":
            self.show_uses(data)

    def tree_key(self, kind):
        rows = self.sidebar.tree.selection()
        if not rows:
            return
        row = rows[0]
        if kind == "trash":
            self.flush(lambda: self.trash(rows))
        elif len(rows) > 1 or not row.entry:
            return
        elif row.role == "graph":
            self.shell.notify(f"{row.path.name} is the graph of {row.path.parent.name}. "
                              "Rename, clone or remove the folder instead.", GOLD)
        elif kind == "rename":
            self.flush(lambda: self.rename(row.path))
        elif row.role == "processor":
            self.clone(row.path)
        elif row.role != "folder":
            self.flush(lambda: self.duplicate_file(row.path))

    def node_key(self, kind):
        key = self.canvas.selected_key()
        if isinstance(key, str) and self.canvas.diagram.names[key].kind != "source":
            if kind == "rename" or self.canvas.diagram.names[key].kind == "node":
                self.diagram_action(kind, key)

    def node_menu(self):
        """+ Node: on the selected wire, after the selected node, or loose in the middle of the view."""
        d = self.doc
        if not d or not d.graph or d.readonly or self.drawing_error:
            raise ValueError("Open a post-processor with a graph to add a node.")
        key = self.canvas.selected_key()
        if key is None:
            centre = self.canvas.mapToScene(self.canvas.viewport().rect().center())
            groups = menus.node_list(self, where="free", point=centre, heading=True)
        else:
            groups = menus.node_list(self, where="after", origin=key, heading=True)
        button = self.sidebar.node
        self.popup(groups, button.mapToGlobal(button.rect().bottomLeft()))

    def open_path(self, path):
        """Open a folder or a file. A file of a post-processor opens as a tab of its graph."""
        path = Path(os.path.abspath(path))
        if path.is_relative_to(studio.EXAMPLES) or path in self.docs and self.docs[path].readonly:
            self.visit(self.buffer(path) if path.is_relative_to(studio.EXAMPLES) else self.docs[path])
            return
        if folder := self.drawing_of(path):
            self.open_drawing(folder)
            return
        cached = self.docs.get(path)
        if cached and cached.outdated and cached is not self.doc:
            self.docs.pop(path)
        if not (cached and cached.pending) and not self.is_folder(path):
            path = checked(self.root, path)
        if self.is_folder(path):
            entry = self.entry_of(path)
            if entry is None:
                inside = sorted((e.path for e in self.items if e.path.parent == path and e.path.suffix in (
                    ".py", ".md", ".txt") and e.kind not in ("Link", "Protected")), key=lambda p: (
                        p.suffix != ".py", not os.access(p, os.X_OK), p.name.casefold()))
                if not inside:
                    self.show_empty(path)
                    return
                entry = inside[0]
            path = entry
        if self.editing() and self.doc.graph and path != self.doc.path and path in self.source_paths:
            self.show_file(path)
            return
        folder = self.folder_of(path)
        home = self.entry_of(folder) if folder else None
        if home and home != path and not (path.name == post_files.ENTRY) and not self.drawing_of(folder):
            graph = self.buffer(home)
            if graph.graph:
                if self.doc is not graph or not self.editing():
                    self.visit(graph)
                self.show_file(path)
                return
        doc = self.buffer(path)
        if self.doc is doc and self.editing():
            self.display_selection(path)
        else:
            self.visit(doc)

    def reload_unchanged(self):
        doc = self.doc
        self.docs = {path: item for path, item in self.docs.items() if item.dirty or item.pending or item.readonly}
        if doc is None:
            return
        if doc.path in self.docs:
            self.render()
        elif doc.path.exists():
            self.doc = None
            self.open_path(doc.path)
        else:
            self.doc = None
            self.open_processor(self.active)

    def refresh_from_disk(self):
        self.reload_unchanged()
        self.refresh()
        self.status()
        self.shell.notify("Files refreshed. Unsaved changes kept.")

    def reveal(self, path):
        self.sidebar.tab("files")
        self.sidebar.search.clear()
        self.sidebar.reveal(path)
        self.sidebar.tree.setFocus()

    def show_uses(self, file):
        paths = library.uses(self.root, file)
        lines = [str(p.relative_to(self.root)) for p in paths]
        body = "\n".join(lines) if lines else "No saved Python file links to it."
        dialog = QMessageBox(self)
        dialog.setWindowTitle("GRUVE · Uses")
        dialog.setTextFormat(Qt.PlainText)
        dialog.setText(f"{file.name}   ·   {len(lines)} direct use{'s' if len(lines) != 1 else ''}")
        dialog.setInformativeText(body + "\n\nDynamic paths and automatic folder steps are not counted.")
        dialog.exec()

    # Moving and removing ---------------------------------------------------------------------------

    def lock(self):
        self.busy = True
        self.source.code.setEnabled(False)
        self.page.setEnabled(False)
        self.status()

    def finished(self):
        self.busy = False
        self.source.code.setEnabled(True)
        self.page.setEnabled(True)
        self.status()

    def trash(self, rows):
        rows = [row for row in rows if row.entry]
        if not rows:
            return
        if graph := next((row for row in rows if row.role == "graph"), None):
            raise ValueError(f"{graph.path.name} is the graph of {graph.path.parent.name}. "
                             "Move the folder to Trash instead.")
        if any(doc.dirty for doc in self.docs.values()):
            raise ValueError("Save open drafts before moving anything to Trash.")
        parents = {row.path for row in rows}
        rows = [row for row in rows if parents.isdisjoint(row.path.parents)]
        title = rows[0].path.name if len(rows) == 1 else f"{len(rows)} items"
        whole = [row for row in rows if row.entry.folder and any(row.path.iterdir())]
        if whole and any(row.path.parent != self.root for row in whole):
            raise ValueError("Empty a sub-folder before moving it to Trash.")
        details = ("A folder moves to Studio’s Trash with everything in it. Restore it from Studio’s front page. "
                   if whole else "") + ("Files go to your desktop Trash." if len(whole) < len(rows) else "")
        if not self.confirm(f"Move {title} to Trash?", details.strip()):
            return
        home = self.home
        paths = [row.path for row in rows]
        self.lock()

        def work():
            from ...shape.filters import gallery
            for row in rows:
                if row in whole:
                    listed = {item["name"]: item for item in gallery.catalog(home, include_graphs=True)}
                    if row.path.name not in listed:
                        raise ValueError(f"{row.path.name} is not a post-processor that Studio can remove whole.")
                    gallery.trash(home, row.path.name, listed[row.path.name]["revision"])
                else:
                    library.trash(home, row.entry, desktop_trash)

        def done(_):
            gone = lambda p: any(p == q or p.is_relative_to(q) for q in paths)
            self.docs = {p: d for p, d in self.docs.items() if not gone(p)}
            self.trail = [p for p in self.trail if not gone(p)]
            lost = self.doc is not None and gone(self.doc.path)
            if lost:
                self.doc = None
            self.active = home.preset()
            self.refresh()
            noted = self.noted is not None and gone(self.noted)  # The folder that was explaining itself.
            if noted:
                self.noted = None
            if lost or (self.source.doc is not None and gone(self.source.doc.path)):
                self.doc = None
                self.open_processor(self.active)
            elif noted and self.doc:
                self.show_book()
            elif noted:
                self.open_processor(self.active)
            self.session.saved.emit()
            self.shell.notify(f"Moved {title} to Trash")

        self.run(work, lambda value: self.safe(lambda: done(value)), finally_=self.finished,
                 change="Move to Trash", finish_on_close=True)

    def rename(self, path):
        entry = self.sidebar.tree.items[path].entry
        if entry is None:
            raise ValueError("Save this draft before renaming it.")
        if is_graph(path):
            raise ValueError(f"{path.name} keeps its name. It is what makes {path.parent.name} a post-processor.")
        name, ok = QInputDialog.getText(self, "Rename", "New name", text=path.name)
        if not ok or name == path.name:
            return
        self.move_many([(path, library.destination(self.root, path.parent, name), entry.stamp)])

    def move_into(self, entries, folder):
        parents = {e.path for e in entries if e.folder}
        entries = [e for e in entries if parents.isdisjoint(e.path.parents)]
        self.move_many([(e.path, folder / e.path.name, e.stamp) for e in entries if e.path.parent != folder])

    def move_many(self, changes):
        if not changes:
            return
        if any(doc.dirty for doc in self.docs.values()):
            raise ValueError("Save the open drafts before moving files and updating their links.")
        previous, target, _ = changes[0]
        title = previous.name if len(changes) == 1 else f"{len(changes)} items"
        location = target if len(changes) == 1 else target.parent
        body = (f"Move {title} to {location.relative_to(self.root.parent)}?\n\n"
                "Links in node() and prompt() update together. Check paths built by custom Python.")
        if any(stamp[2] & 0o111 and not src.is_dir() and not is_graph(src) for src, _, stamp in changes):
            body += "\nMoving an executable can change what its folder runs."
        if not self.confirm("Move " + title, body):
            return
        home = self.home
        paths = {old: new for old, new, _ in changes}
        self.lock()

        def done(count):
            self.active = home.preset()
            doc = self.doc
            self.docs.clear()
            self.trail.clear()
            self.doc = None
            self.sidebar.search.clear()
            self.refresh()
            if doc is not None and doc.path.is_relative_to(self.root):
                self.open_path(library.translated(doc.path, paths))
            else:
                self.open_processor(self.active)
            self.sidebar.reveal(target)
            self.session.saved.emit()
            self.shell.notify(f"Moved {title}   ·   Updated {count} linked file{'s' if count != 1 else ''}")

        self.run(lambda: library.move_many(home, changes), lambda count: self.safe(lambda: done(count)),
                 finally_=self.finished, finish_on_close=True)

    def tidy(self):
        """Move loose files into folders. Drafts of files that are not saved yet stay open."""
        dialog = Tidy(self, Path(self.session.state).parent / "studio-layouts")
        try:
            moved = dialog.run()
        finally:
            dialog.deleteLater()
        if moved is None:
            return
        # Saved files are read again from where they are now. A draft that is not on disk did not move.
        self.docs = {p: d for p, d in self.docs.items() if d.pending}
        was = self.doc if self.doc and self.doc.path in self.docs else None
        self.doc = None
        self.trail.clear()
        self.active = self.home.preset()
        self.refresh()
        if was:
            self.open_path(was.path)
        else:
            self.open_processor(self.active)
        self.session.saved.emit()
        self.shell.notify(f"Moved {moved} file{'s' if moved != 1 else ''} into folders. Links were updated.")

    # Creating ----------------------------------------------------------------------------------

    def new_processor(self):
        if self.reviewing():
            return
        if self.creating():
            self.creator.name.setFocus()
        else:
            self.flush(self.create_processor)

    def create_processor(self):
        self.book.setCurrentWidget(self.creator)
        self.creator.begin()
        self.initial = self.creator.name
        for button in (self.sidebar.create, self.sidebar.node):  # Their sheet is open. Neither applies now.
            button.setEnabled(False)
        self.show_keys()

    def created(self, path, name):
        """A new folder is on disk. Show it, and say that dictation does not use it yet."""
        self.sidebar.search.clear()
        if not self.drawing_of(path):
            self.sidebar.tab("files")
        self.refresh()
        self.open_path(path)
        self.session.saved.emit()
        if self.drawing_open():  # An empty canvas needs the list of nodes beside it.
            self.sidebar.tab("nodes")
            self.visual.canvas.setFocus()
        self.shell.notify(f"Created presets/{name}/. Nothing uses it for dictation yet.", delay=5000)

    def clone(self, origin):
        """Copy a post-processor, or a loose script, into a folder of its own under a new name."""
        def ask():
            if any(d.dirty and (p == origin or p.is_relative_to(origin)) for p, d in self.docs.items()):
                raise ValueError(f"Save {origin.name} before cloning it. A clone copies the saved files.")
            dialog = Clone(self, origin)
            try:
                name = dialog.run()
            finally:
                dialog.deleteLater()
            if name is None:
                return
            home, owner = self.home, str(origin.relative_to(self.root))
            self.run(lambda: studio.duplicate_processor(home, owner, name),
                     lambda made: self.safe(lambda: self.created(self.root / made, name)),
                     change="Clone post-processor", finish_on_close=True)
        self.flush(ask)

    def draw_as_nodes(self, folder):
        """Turn a Python post-processor into a graph of nodes in the same folder, and open that."""
        def ask():
            if any(d.dirty or d.pending for p, d in self.docs.items() if p.is_relative_to(folder)):
                raise ValueError(f"Save {folder.name} first. The nodes are made from the saved files.")
            made = redraw.recipe(folder)
            if made is None:
                raise ValueError(f"{folder.name} has changed and cannot be drawn. Nothing was changed.")

            def drawn(kept):
                self.docs = {path: doc for path, doc in self.docs.items() if not path.is_relative_to(folder)}
                self.trail = [path for path in self.trail if path in self.docs]
                self.doc = None
                self.refresh()
                self.open_path(folder)
                self.session.saved.emit()
                self.shell.notify(f"{folder.name} is made of nodes now. The Python files are in "
                                  f"{kept.relative_to(self.root.parent)}.", delay=7000)
            home = self.home
            self.run(lambda: redraw.apply(home, [made]), lambda kept: self.safe(lambda: drawn(kept)),
                     change="Open as nodes", finish_on_close=True)
        self.flush(ask)

    def describe_in_chat(self):
        """Leave the New sheet for a conversation that drafts the folder instead."""
        if self.creating() and self.doc:
            self.book.setCurrentWidget(self.desk)
            self.layout_mode(self.mode)
        elif self.creating():
            self.show_blank()
        self.sidebar.tab("chat")
        self.chat.limit("new")

    def cancel_create(self):
        if self.doc:
            self.book.setCurrentWidget(self.desk)
            self.layout_mode(self.mode)
            self.initial.setFocus()
        elif self.visual is not None and self.visual.levels:
            self.open_drawing(self.visual.levels[0].doc.path.parent)
        elif self.items:
            self.show_blank()
        else:
            self.shell.back()

    def ask_name(self, kind, parent):
        title, base, ext, source = KINDS[kind]
        proposed = studio.unique(parent, base, ext).name
        where = parent.relative_to(self.root.parent)
        name, ok = QInputDialog.getText(self, "New " + title, f"File name in {where}/", text=proposed)
        if not ok:
            return None, source
        if not name.endswith(ext):
            name = name.removesuffix(".py") + ext
        if name == post_files.ENTRY:
            raise ValueError(f"{post_files.ENTRY} is the graph. Choose another name for a function.")
        return library.destination(self.root, parent, name), source

    def new_file(self, kind, *, folder=None, where=None, origin=None, point=None):
        """A new function or prompt, in a folder or wired into the open graph in the same step."""
        if folder is None:
            if where != "free":  # Find out that the place is ambiguous before asking for a name.
                studio.insertion_point(self.canvas.diagram, origin if where == "after" else self.doc.focus)
            target, source = self.ask_name(kind, self.doc.path.parent)
            if target is None:
                return
            self.attach(target, where=where, origin=origin, point=point, create=source)
        else:
            target, source = self.ask_name(kind, folder)
            if target is None:
                return
            library.save(self.home, target, source, None)
        self.refresh()
        if folder is not None:
            self.open_path(target)
        self.sidebar.reveal(target)
        self.session.saved.emit()
        self.shell.notify("Created " + target.name)

    def copies(self, path, folder):
        """A file from elsewhere and the prompts beside it, as new files of this folder."""
        doc = self.docs.get(path) or studio.open_file(self.root, path)
        target = studio.unique(folder, path.name[:-len(path.suffix)] if path.suffix else path.name, path.suffix)
        made = {target: doc.source}
        for linked in studio.linked_paths(doc):
            if linked.parent == path.parent and linked.suffix in (".md", ".txt") and \
                    not os.path.lexists(folder / linked.name):
                other = self.docs.get(linked) or studio.open_file(self.root, linked)
                made[folder / linked.name] = other.source
        return target, made

    def copy_file(self, path, folder):
        target, made = self.copies(path, folder)
        for file, text in made.items():
            library.save(self.home, file, text, None)
        self.refresh()
        self.open_path(target)
        self.session.saved.emit()
        self.shell.notify(f"Copied {path.name} into {folder.name}/")

    def duplicate_file(self, path):
        doc = self.docs.get(path) or studio.open_file(self.root, path)
        stem = path.name[:-len(path.suffix)] if path.suffix else path.name
        target = studio.unique(path.parent, stem + "-copy", path.suffix)
        library.save(self.home, target, doc.source, None)
        self.refresh()
        self.open_path(target)
        self.session.saved.emit()
        self.shell.notify(f"Created {target.name}")

    # Saving and using ---------------------------------------------------------------------------

    def save(self):
        if not self.editing():
            if self.creating():
                self.creator.submit()
            return

        def write():
            self.draft_key = None
            if any(item.dirty or item.pending for item in self.group(self.doc)):
                self.write(self.doc)
            else:
                self.shell.notify("No unsaved changes")
        self.flush(write)

    def write(self, doc):
        """Save through the one call that a caller without a window uses too."""
        group = self.group(doc)
        changed = [d for d in group if d.dirty or d.pending]
        if not changed:
            return
        for item in group:
            if not is_graph(item.path):
                continue
            if item.graph:
                syntax.read(item.source).diagram.validate(runnable=True)
            elif not studio.callable_source(item.source):
                raise ValueError(f"{post_files.ENTRY} needs a graph or a process function.")
        home = self.home
        names = ", ".join(d.name if is_graph(d.path) else d.path.name for d in changed)
        self.lock()

        def done(created):
            for item in changed:
                item.owner = studio.owner_of(self.root, item.path)
                if self.source.doc is item:
                    self.source.code.mark_saved(item.original)
            if doc.graph:
                self.store_layout(doc)
            self.draft_key = None
            self.source.files(self.source_paths, self.source.doc.path)
            self.session.saved.emit()
            made = ", ".join(folder.name for folder in created)
            self.shell.notify(f"Created {made}. Nothing uses it for dictation yet." if made else "Saved " + names)

        self.run(lambda: author.save(home, changed), lambda created: self.safe(lambda: done(created)),
                 finally_=self.finished, change="Save post-processor", finish_on_close=True)

    def apply(self):
        def choose():
            self.draft_key = None
            if any(d.dirty or d.pending for d in self.group(self.doc)):
                raise ValueError("Save changes first. Dictation uses the saved files.")
            name = self.use_name()
            if not name:
                raise ValueError("Dictation cannot use this file on its own.")
            self.use_for_dictation(name)
        self.flush(choose)

    def use_for_dictation(self, name):
        if not name:
            raise ValueError("Dictation cannot use this folder. It needs a graph or an executable script.")
        if any((d.dirty or d.pending) and self.folder_of(p) == self.root / name for p, d in self.docs.items()):
            raise ValueError(f"Save the changes in {name} first. Dictation uses the saved files.")
        self.apply_named(name)

    def discard_changes(self, path):
        """Drop the unsaved edits of one file, or of every file in a folder. Saved files stay as they are."""
        inside = [p for p, d in self.docs.items() if (d.dirty or d.pending) and not d.readonly
                  and (p == path or p.is_relative_to(path))]
        if not inside:
            return
        title = path.name if inside == [path] else f"{len(inside)} file{'s' if len(inside) != 1 else ''} in {path.name}"
        never = all(self.docs[p].pending for p in inside)
        if not self.confirm(f"Discard unsaved changes to {title}?",
                            "It was never saved. Nothing on disk changes." if never
                            else "The saved files stay as they are. The edits cannot be brought back."):
            return
        shown = self.source.doc.path if self.source.doc else None
        current = self.doc
        for item in inside:
            self.docs.pop(item)
        self.trail = [p for p in self.trail if p not in inside]
        self.bench.reset()
        self.draft_key = None
        if current is not None and current.path in inside:
            self.doc = None
            self.refresh()
            if current.path.exists():
                self.open_path(current.path)
            else:
                self.open_processor(self.active)
            return
        self.refresh()
        if current is not None:
            self.render()
            if shown and shown in self.source_paths:
                self.display_selection(shown)

    def source_action(self, operation, data):
        if self.opening:
            return
        if operation == "changed":
            self.sync_editor(self.source.code.text())
        elif operation == "close":
            if data:
                self.flush(lambda: self.discard_changes(self.source.doc.path))
            elif self.trail:
                self.previous()
            else:
                self.shell.back()
        elif operation == "source":
            path = Path(os.path.abspath(data))
            self.flush(lambda: self.show_file(path) if self.doc.graph else self.open_path(path))
        elif operation == "tab-menu":
            self.popup(menus.tab(self, data[0]), data[1])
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
        if not self.editing() or self.source.isHidden() or self.source.doc.readonly:
            self.shell.notify("Open an editable file to insert a snippet.", GOLD)
            return
        self.source.code.setFocus()
        self.source.code.insert(text, lambda ok: None if ok else self.shell.warn("Place the cursor in Insert mode."))

    # Chat --------------------------------------------------------------------------------------

    def chat_about(self, paths, *, show=True):
        self.chat.attach(paths)
        if show:
            self.sidebar.tab("chat")
        else:
            names = ", ".join(p.name for p in paths)
            self.shell.notify(f"Chat will read {names}. Open Chat with Alt 3.")

    def chat_about_node(self, key):
        path = self.node_path(self.canvas.diagram.names[key])
        self.sidebar.tab("chat")
        self.chat.attach([self.folder_of(path) or path], node=True)

    def staged(self, proposal):
        """A proposal became drafts. Show the first of them, saved nowhere yet."""
        self.draft_key = None
        self.refresh()
        created = proposal.created
        changed = list(proposal.changes)
        first = created[0] / post_files.ENTRY if created and created[0] / post_files.ENTRY in self.docs else None
        if first is None and self.doc and (self.doc.path in changed or set(changed) & set(self.source_paths)):
            self.bench.reset()
            self.render()
            shown = next((p for p in changed if p in self.source_paths), None)
            if shown and shown != self.doc.path:
                self.show_file(shown)
        elif first or changed:
            self.open_path(first or changed[0])
        self.shell.notify("Drafts are open. Nothing is saved until you press Save.")

    # The graph ---------------------------------------------------------------------------------

    def diagram_action(self, op, data):
        if self.busy:
            return
        if op == "menu":
            key, point = data
            where = (self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(point)) if point is not None
                     else self.inputs.mapToGlobal(self.inputs.rect().topLeft()))
            self.safe(lambda: self.popup(menus.canvas(self, key, point), where))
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
            return
        if op == "pick":
            self.canvas.show_diagram(diagram, d.positions, data, fit=False)
            self.refresh_receipts()
            return
        if op in ("open", "uses", "trial"):
            if isinstance(data, tuple):
                if not d.readonly and op == "open":
                    self.inputs.rename_port()
                return
            if not data:
                return
            b = diagram.names[data]
            if not b.path:
                self.display_selection(d.path)
                if self.mode == "graph":
                    self.layout_mode("both")
                return
            path = self.node_path(b)
            if op == "uses":
                self.show_uses(path)
            elif op == "trial":
                # A one-off. What Run test means stays where the person set it.
                self.try_doc(self.buffer(path))
            elif self.buffer(path).graph:
                self.visit(self.buffer(path))
            else:
                self.show_file(path)
                self.source.code.setFocus()
            return
        if d.readonly:
            raise ValueError("This graph is read only.")
        if op == "add":
            origin, point = data
            where = self.canvas.viewport().mapToGlobal(self.canvas.mapFromScene(point))
            self.popup(menus.node_list(self, where="branch", origin=origin, point=point, heading=True), where)
        elif op == "drop":
            self.attach(Path(data[0]), where="free", point=data[1])
        elif op == "connect":
            origin, target = data
            origin, port = origin if isinstance(origin, tuple) else (origin, "")  # Dragged from a named output.
            wires = (*diagram.names[target].wires, Wire(origin, port))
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
            name, ok = QInputDialog.getText(self, "Rename node", "Name in the graph, as a Python name", text=data)
            if ok and name != data:
                positions = dict(d.positions)
                if data in positions:
                    positions[name] = positions.pop(data)
                self.modify(diagram.rename(data, name), name, positions)
        elif op == "duplicate":
            self.duplicate_node(data)

    def duplicate_node(self, key):
        """A copy of the node's file beside the original, not connected to anything yet."""
        path = self.node_path(self.canvas.diagram.names[key])
        doc = self.buffer(path)
        folder = self.doc.path.parent
        target = studio.unique(folder, path.name[:-len(path.suffix)] + "-copy", path.suffix)
        block = self.canvas.blocks[key]
        self.attach(target, where="free", point=block.sceneBoundingRect().center() + QPointF(0, DY),
                    create=doc.source)
        self.refresh()
        self.session.saved.emit()
        self.shell.notify(f"Created {target.name}. Connect it where you need it.")

    def node_path(self, b):
        root = studio.EXAMPLES if self.doc.path.is_relative_to(studio.EXAMPLES) else self.root
        path = Path(os.path.abspath(self.doc.path.parent / b.path))
        return checked(root, path, exists=not (path in self.docs and self.docs[path].pending))

    def declared(self, b):
        """What a node's file says it takes and returns, including unsaved edits. None when it cannot be read."""
        try:
            return signature.read(self.buffer(self.node_path(b)).source)
        except (OSError, ValueError):
            return None

    def is_nested(self, b):
        """Whether a node runs another graph. Entering it opens that graph."""
        try:
            return bool(b.path) and self.buffer(self.node_path(b)).graph
        except (OSError, ValueError):
            return False

    def modify(self, diagram, key, positions=None, *, new_files=None):
        doc = self.doc
        if doc.readonly or self.busy:
            return
        rewrite = syntax.read(doc.source).write(diagram)
        syntax.read(rewrite)
        # A declined insertion must leave neither an unused file nor an
        # unsaved call to a function we failed to create.
        for path, code in (new_files or {}).items():
            library.save(self.home, path, code, None)
        doc.edit(rewrite, focus=key, positions=positions)
        self.bench.reset()
        self.canvas.show_diagram(diagram, doc.positions, key, fit=not bool(doc.positions))
        self.inputs.select(diagram, self.canvas.selected_key(), doc.readonly)
        self.follow.stop()
        if new_files:
            self.items = library.entries(self.root)
        self.display_selection()
        self.sidebar.fill(self.items, self.active_path, doc.path)
        self.sidebar.reveal(self.source.doc.path)
        self.status()

    def attach_free(self, path):
        centre = self.canvas.mapToScene(self.canvas.viewport().rect().center())
        key = self.canvas.selected_key()
        self.attach(path, where="after" if key else "free", origin=key, point=None if key else centre)

    def attach(self, path, *, where="after", origin=None, point=None, paste=False, create=None):
        """Put a file into the open graph: spliced in after `origin`, as a branch of it, or unconnected.

        A file from another folder is copied in first, so the folder stays complete on its own.
        """
        d = self.doc
        if d.readonly:
            raise ValueError("This graph is read only.")
        if not d.graph or self.drawing_error:
            raise ValueError("Open a graph before adding a node.")
        diagram = self.canvas.diagram
        made = {}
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
                raise ValueError("Choose a graph or a file with a process function.")
            if create is not None:
                made[file] = create
            elif file.parent != d.path.parent and not file.is_relative_to(d.path.parent):
                file, made = self.copies(file, d.path.parent)
            relative = os.path.relpath(file, d.path.parent)
            if where == "branch":
                updated, key = diagram.add(relative, origin)
            elif where == "free":
                updated, key = diagram.add(relative)
            else:
                updated, key = studio.insert(diagram, relative, origin if origin is not None else d.focus)
        positions = self.canvas.placement(updated, key, point) if point is not None or d.positions else {}
        self.modify(updated, key, positions, new_files=made)
        if made and create is None:
            self.session.saved.emit()
            self.shell.notify("Copied " + ", ".join(p.name for p in made) + f" into {d.path.parent.name}/")

    def test_path(self, path):
        doc = self.buffer(path)
        if self.doc is None:
            self.open_path(path)
        self.try_doc(doc)

    def is_node(self, entry):
        if entry.path.suffix != ".py" or entry.kind in ("Folder", "Link", "Protected"):
            return False
        if doc := self.docs.get(entry.path):
            return studio.callable_source(doc.source)
        try:
            describe(entry.path, entry.stamp)
        except (OSError, ValueError, RecursionError):
            return False
        return True
