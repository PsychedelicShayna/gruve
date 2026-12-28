"""The files that are open. Each has one editor, and the text in it is the truth until it is saved.

Edits from the canvas go through the same editor as typing, so there is one history to undo. When a file
changes on the disk, an editor without changes of its own takes the new text, and any other one asks.
"""
from dataclasses import replace
import os
from pathlib import Path

from PySide6.QtCore import QFileSystemWatcher, QObject, QTimer, Signal

from gruve.apps.editor import CodeEditor
from gruve.apps.editor.languages import LANGUAGES
from gruve.nodes.folder import read_text, write_text
from gruve.nodes.links import move_path
from gruve.nodes.reader import Refused
from gruve.nodes.writer import CannotEdit

from .look import name

ENDINGS = {".py": "python", ".md": "markdown", ".json": "json"}
KEPT = 8    # Editors without changes that stay open, because each has a Neovim of its own.
LANDED = 30  # Milliseconds until an editor has told of the last move of its cursor.


class Buffer:
    """One open file. `path` is a text for a file of the folder, and a Path for any other."""

    def __init__(self, path, place, text, editor):
        self.path, self.place, self.disk, self.editor = path, place, text, editor
        self.is_ours = isinstance(path, str)
        self.is_gone = False  # Deleted by somebody else.
        self.moves = 0        # Moves of the cursor that are our doing, and still on their way.

    @property
    def text(self):
        return self.editor.text()

    @property
    def is_changed(self):
        return self.is_ours and (self.editor.modified or self.is_gone)

    def move(self, work):
        """Do something that moves the cursor, without taking that for the person's own doing."""
        self.moves += 1

        def land():
            self.moves -= 1
        work()
        # Neovim can answer first and tell of its cursor after that, but not later than its next answer.
        self.editor.read(lambda _: self.editor.read(lambda _: QTimer.singleShot(LANDED, land)))


class Buffers(QObject):
    changed = Signal(object)          # The text of a file, by its path.
    saved = Signal(object)
    save_wanted = Signal(object)      # :w in the editor of a file.
    disk_changed = Signal(object)     # A file with changes of ours is another one on the disk now, or gone.
    folder_changed = Signal()         # Something came, went or changed on the disk.
    closed = Signal(object)           # The editor of a file goes away now.
    refused = Signal(str)             # An edit was not possible, and why.
    leaving = Signal()                # :q in an editor.

    def __init__(self, folder, services, parent):
        super().__init__(parent)
        self.folder, self.services, self.host = folder, services, parent
        self.open_ones = {}  # In the order of use, the latest last.
        self.editing = 0  # Edits that are not in their text yet.
        self.font_size = None  # Pixels, once somebody chose another size in one of them.
        self.watcher = QFileSystemWatcher(self)
        self.soon = QTimer(self, singleShot=True, interval=80)
        self.soon.timeout.connect(self.look)
        self.watcher.directoryChanged.connect(lambda _: self.soon.start())
        self.watcher.fileChanged.connect(lambda _: self.soon.start())
        self.watch()

    # Opening ------------------------------------------------------------------------------

    def open(self, path):
        """The buffer of a file, which is read now if it is not open yet. Raises OSError or ValueError."""
        buffer = self.open_ones.pop(path, None)
        if not buffer:
            is_ours = isinstance(path, str)
            place = self.folder.place(path) if is_ours else path
            if is_ours:  # Before it is read, so that no change in between is missed.
                self.watcher.addPath(str(place))
            text = read_text(place)
            editor = name(CodeEditor(self.services, parent=self.host), "Source")
            editor.hide()
            language = LANGUAGES[ENDINGS.get(Path(place).suffix.lower(), "text")]
            try:
                editor.open(text, language if is_ours else replace(language, checked=False), str(path),
                            read_only=not is_ours)
            except ValueError:
                editor.dispose()
                editor.deleteLater()
                raise
            if self.font_size:
                editor.set_font_size(self.font_size)
            buffer = Buffer(path, place, text, editor)
            editor.font_size_changed.connect(self._note_font_size)
            editor.changed.connect(lambda: self._note(buffer))
            editor.modified_changed.connect(lambda _: self._note(buffer))
            editor.save_requested.connect(lambda: self.save_wanted.emit(buffer.path))
            editor.close_requested.connect(lambda is_forced: self._leave(buffer, is_forced))
        self.open_ones[path] = buffer
        return buffer

    def _note(self, buffer):
        if buffer.is_ours:
            if buffer.is_changed:
                self.folder.drafts[buffer.path] = buffer.text
            else:
                self.folder.drafts.pop(buffer.path, None)
        self.changed.emit(buffer.path)

    def _note_font_size(self, pixels):
        """Every source has the same size, so that it stays when another one is shown."""
        if pixels != self.font_size:
            self.font_size = pixels
            for buffer in self.open_ones.values():
                buffer.editor.set_font_size(pixels)

    def _leave(self, buffer, is_forced):
        """After :q! the changes go, as in Vim. One undo brings them back."""
        if is_forced and buffer.is_ours and buffer.editor.modified:
            self.load(buffer.path, buffer.disk)
        self.leaving.emit()

    def tidy(self, visible):
        """Close what was not used for longest, unless it has changes or is visible."""
        idle = [path for path, buffer in self.open_ones.items() if not buffer.is_changed and path not in visible]
        for path in idle[:max(len(self.open_ones) - KEPT, 0)]:
            self.close(path)

    def close(self, path):
        buffer = self.open_ones.pop(path, None)
        if buffer:
            self.closed.emit(path)
            self.folder.drafts.pop(path, None)
            buffer.editor.dispose()
            buffer.editor.deleteLater()

    def find_changed(self):
        return [path for path, buffer in self.open_ones.items() if buffer.is_changed]

    # Editing ------------------------------------------------------------------------------

    def edit(self, path, change, done=None, refuse=None):
        """Show what `change(text)` makes of a text, as one step to undo. Then call `done()`.

        The text is taken after every key that is still on its way. `change` may raise CannotEdit, and then
        `refuse()` is called.
        """
        buffer = self.open(path)
        editor = buffer.editor

        def work(text):
            self.editing -= 1
            if text is None:
                self.refused.emit("The text was still moving. Please try that again.")
                return
            try:
                new = change(text)
            except CannotEdit as refusal:
                self.refused.emit(str(refusal))
                if refuse:
                    refuse()
                return
            if new == text:
                if done:
                    done()
                return

            def replace_text():
                if editor.is_typing:  # Otherwise one undo would also take back what was typed before.
                    editor.go_to(*editor.surface.find_caret_place())
                editor.replace_all(new)
            self.editing += 1
            buffer.move(replace_text)
            editor.read(finish)

        def finish(new):
            self.editing -= 1
            if new is not None:  # Without Neovim, the editor tells of a change only after this.
                self.folder.drafts[path] = new
            if done:
                done()

        self.editing += 1
        editor.read(work)

    def settle(self, done):
        """Call `done()` once every key and every edit is in its text."""
        waiting = [*self.open_ones.values()]

        def count(_):
            waiting.pop()
            if not waiting:
                self.settle(done) if self.editing else done()
        for buffer in [*waiting]:
            buffer.editor.read(count)
        if not self.open_ones:
            done()

    # Saving -------------------------------------------------------------------------------

    def save(self, paths=None, done=None):
        """Write the changed files, or these. `done(ok)` comes after the last one."""
        waiting = [path for path in (self.find_changed() if paths is None else paths) if isinstance(path, str)]
        results = []

        def finish(path, is_good):
            results.append(is_good)
            if is_good:
                self.saved.emit(path)
            if len(results) == len(waiting) and done:
                done(all(results))

        if not waiting and done:
            done(True)
        for path in waiting:
            self._save_one(self.open_ones[path], finish)

    def _save_one(self, buffer, finish):
        def write(text):
            if text is None:
                self.refused.emit(f"{buffer.path} was still changing. Please save again.")
                finish(buffer.path, False)
                return
            try:
                buffer.place.parent.mkdir(parents=True, exist_ok=True)
                write_text(buffer.place, text)
            except OSError as error:
                self.refused.emit(f"{buffer.path} could not be saved: {error.strerror}.")
                finish(buffer.path, False)
                return
            buffer.disk, buffer.is_gone = text, False
            buffer.editor.mark_saved(text)
            self.folder.drafts.pop(buffer.path, None)
            finish(buffer.path, True)
        buffer.editor.read(write)

    # The disk -----------------------------------------------------------------------------

    def watch(self):
        """Hear of changes to every folder and file, because a graph can use files that are not open here.

        Everything is watched anew. A file that was replaced lives on without its name while somebody has it
        open, as Pyright does, and then we would go on hearing of the old one only.
        """
        wanted = {str(buffer.place) for buffer in self.open_ones.values() if buffer.is_ours and buffer.place.exists()}
        for place, folders, files in os.walk(self.folder.home):
            folders[:] = filter(self.folder.is_shown, folders)
            wanted |= {place, *(os.path.join(place, one) for one in (*folders, *filter(self.folder.is_shown, files)))}
        known = [*self.watcher.files(), *self.watcher.directories()]
        if known:
            self.watcher.removePaths(known)
        if wanted:
            self.watcher.addPaths([*wanted])

    def look(self):
        """Take over what others changed on the disk."""
        self.watch()  # Before anything is read, so that no change in between is missed.
        for buffer in [*self.open_ones.values()]:
            if not buffer.is_ours:
                continue
            try:
                text = read_text(buffer.place)
            except (OSError, UnicodeDecodeError):
                if not buffer.is_gone:
                    buffer.is_gone = True
                    self._note(buffer)
                    self.disk_changed.emit(buffer.path)
                continue
            was_gone, buffer.is_gone = buffer.is_gone, False
            if text == buffer.disk:
                if was_gone:
                    self._note(buffer)
                continue
            if text == buffer.text:
                buffer.disk = text
                buffer.editor.mark_saved(text)
            elif not buffer.editor.modified:
                self.load(buffer.path, text)
            else:
                self.disk_changed.emit(buffer.path)
        self.folder_changed.emit()

    def load(self, path, text=None):
        """Show the text from the disk instead of ours."""
        buffer = self.open_ones[path]
        buffer.disk = read_text(buffer.place) if text is None else text
        buffer.move(lambda: buffer.editor.replace_all(buffer.disk))
        buffer.editor.mark_saved(buffer.disk)

    def keep(self, path):
        """Our text is the right one. The next save replaces the other."""
        buffer = self.open_ones[path]
        try:
            buffer.disk = read_text(buffer.place)
            buffer.editor.mark_saved(buffer.disk)
        except (OSError, UnicodeDecodeError):
            pass

    def rename(self, path, new, place):
        """A file has another path now. Its editor stays."""
        buffer = self.open_ones.pop(path)
        buffer.path, buffer.place = new, place
        self.open_ones[new] = buffer
        if path in self.folder.drafts:
            self.folder.drafts[new] = self.folder.drafts.pop(path)
        return buffer

    def follow_moves(self, moves):
        """Files moved on the disk, and what names them there was changed. Now the open texts do the same.

        `moves` is {old path: new path}. Gives the paths of the texts that could not be read.
        """
        unread = []
        for path, buffer in [*self.open_ones.items()]:
            if not buffer.is_ours:
                continue
            has_changes = buffer.is_changed
            new = move_path(path, moves)
            if new:
                self.rename(path, new, self.folder.place(new))
            if not has_changes:
                self.load(buffer.path)
                continue
            try:
                buffer.disk = read_text(buffer.place)
                text = self.folder.follow(buffer.text, path, moves)
            except (Refused, OSError, UnicodeDecodeError):
                unread.append(buffer.path)
                continue
            if text != buffer.text:
                buffer.move(lambda editor=buffer.editor, text=text: editor.replace_all(text))
            buffer.editor.mark_saved(buffer.disk)
        return unread

    def dispose(self):
        for path in [*self.open_ones]:
            self.close(path)
