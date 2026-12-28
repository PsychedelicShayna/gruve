"""Dictating through a file of the folder: begin and end that, and show what the last dictation did."""
from PySide6.QtCore import QFileSystemWatcher, QObject, QPoint

from gruve.nodes import reader, take
from gruve.nodes.dictation import Dictation
from gruve.nodes.writer import CannotEdit

from . import menus
from .look import name, set_look


class Dictating(QObject):
    def __init__(self, window):
        super().__init__(window)
        self.window, self.folder = window, window.folder
        self.dictation = Dictation(window.folder, window.presets)
        self.links = {}  # What GRUVE has in its list of this folder: path to Link.
        self.used = ""   # The path of the one that it dictates through now.
        self.button, self.last = window.drawing.dictate_button, window.bench.last
        self.button.clicked.connect(self.press)
        window.bench.last_wanted.connect(self.show_last)
        self.watcher = QFileSystemWatcher(self)
        self.watcher.directoryChanged.connect(lambda _: window.soon.start())

    @property
    def root(self):
        """The file whose graph is open, or the one from which somebody went into the graph that is."""
        trail = self.window.wiring.trail
        return trail[0].file if trail else ""

    # What is going on ------------------------------------------------------------------------

    def refresh(self):
        """Bring what GRUVE has up to date with what is saved here."""
        try:
            self.dictation.refresh()
        except OSError as error:
            self.window.say(f"GRUVE's copy could not be brought up to date: {error}.", is_bad=True)

    def look(self):
        """Take in what GRUVE uses now. That can also be changed there."""
        self.links = self.dictation.find_links()
        self.used = next((path for path, link in self.links.items() if self.dictation.is_active(link)), "")
        self.watch()

    def show(self):
        """Say it for the graph that is open, and whether there is a last dictation to look at."""
        root, link = self.root, self.links.get(self.root)
        is_used = bool(root) and root == self.used
        said = "Used for dictation" if is_used else "Use for dictation"
        name(self.button, said).setText(said)
        self.button.setToolTip("GRUVE sends what you dictate through this file" if is_used else
                               "Let GRUVE send what you dictate through this file")
        set_look(self.button, "used" if is_used else "")
        self.button.setVisible(is_used or bool(root) and self.folder.describe(root).kind == "post-processor")
        self.last.setVisible(bool(link and self.dictation.read_last(link)))

    def watch(self):
        """Hear when GRUVE chooses something else, and when a dictation is over."""
        last = take.find_folder()
        if last and self.links:
            try:
                last.mkdir(mode=0o700, exist_ok=True)
            except OSError:
                pass  # Then there is no last dictation to wait for either.
        places = {str(place) for place in (self.dictation.presets, self.dictation.presets.parent, last)
                  if place and place.is_dir()}
        new = places - {*self.watcher.directories()}
        if new:
            self.watcher.addPaths([*new])

    def make_marks(self):
        """What stands next to the files in the tree."""
        return {path: "in use" if path == self.used else "in GRUVE" for path in self.links}

    # Begin and end ---------------------------------------------------------------------------

    def add_rows(self, menu, path, is_runnable):
        """The rows for a file, in its menu."""
        if is_runnable and path != self.used:
            menu.add("Use for dictation", lambda: self.use(path), tip="GRUVE sends what you dictate through this file")
        if path == self.used:
            menu.add("Stop using for dictation", lambda: self.stop(path))
        elif path in self.links:
            menu.add("Take out of GRUVE's list", lambda: self.stop(path))

    def press(self):
        if self.root != self.used:
            self.use(self.root)
            return
        menu = menus.Menu(self.window)
        self.add_rows(menu, self.root, True)
        menu.popup(self.button.mapToGlobal(QPoint(0, self.button.height() + 2)))

    def find_problem(self, path):
        """What keeps a saved file from running, or None."""
        try:
            graph = self.folder.read_module(path).graphs.get("process")
        except reader.Refused as problem:
            return problem
        except (OSError, UnicodeDecodeError) as error:
            return reader.Refused(0, str(error))
        return graph if isinstance(graph, reader.Refused) else None

    def use(self, path, called=""):
        """Let GRUVE dictate through a file. Everything is saved first, because GRUVE reads what is on the disk."""
        window = self.window

        def begin(is_good):
            if not is_good:
                return  # What is in the way was said already.
            problem = self.find_problem(path)
            if problem:
                window.say(f"{path} cannot be used yet. Line {problem.line}: {problem.why}", is_bad=True)
                return
            try:
                link = self.dictation.use(path, called)
            except CannotEdit as refusal:
                self.ask_name(path, refusal)
                return
            except OSError as error:
                window.say(f"GRUVE's folder cannot be written: {error}.", is_bad=True)
                return
            why = self.dictation.select(link)
            window.reread()
            if why:
                window.say(f"{link.name} is in GRUVE's list now. Choose it there under Post-processor, because GRUVE "
                           f"could not be asked to: {why}.", is_bad=True)
            else:
                window.say(f"GRUVE dictates through {path} now. What you save here counts from the next dictation on.")
        window.save(then=begin)

    def ask_name(self, path, refusal):
        """GRUVE has something else with this name."""
        name = path.rpartition("/")[2].removesuffix(".py")
        number = 2
        while True:
            try:
                self.dictation.check_free(f"{name}-{number}")
                break
            except CannotEdit:
                number += 1
        self.window.filing.ask(
            f"What should GRUVE call {path}?", str(refusal), field="Name", value=f"{name}-{number}",
            check=self.dictation.check_free,
            buttons=[("Use this name", lambda typed: self.use(path, typed), "primary"), ("Cancel", None, "")])

    def stop(self, path):
        """Take a file out of GRUVE's list. Whether that worked."""
        window, link, was_used = self.window, self.links[path], path == self.used
        try:
            before, why = self.dictation.let_go(link)
            if why:
                window.say(f"GRUVE still uses {path}. Choose something else there under Post-processor first, because "
                           f"GRUVE could not be asked to: {why}.", is_bad=True)
                return False
            changed = self.dictation.remove(link)
        except OSError as error:
            window.say(f"GRUVE's folder cannot be changed: {error}.", is_bad=True)
            return False
        said = f"{path} is not used for dictation any more." if was_used else f"{path} is not in GRUVE's list any more."
        if was_used:
            said += f" GRUVE uses {before.removesuffix('.post.py')} again." if before else \
                " Your words are pasted as you say them."
        if changed:
            said += f" Somebody else changed {', '.join(changed)} there, so that stays."
        window.reread()
        window.say(said)
        return True

    # The last one ----------------------------------------------------------------------------

    def show_last(self):
        """Show what the last dictation did, as if its words had been tried here."""
        link = self.links.get(self.root)
        last = link and self.dictation.read_last(link)
        if last:
            self.window.trying.show_last(last)
