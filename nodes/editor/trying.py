"""Try words on the graph: run them, and show what became of them on the canvas and on the bench."""
import time

from PySide6.QtCore import QObject, QTimer

from gruve.nodes import links
from gruve.nodes.writer import find_pins_start

from .bench import make_rows
from .runner import Runner

REDRAW = 40  # Milliseconds between two pictures of a run.


def find_code(text):
    """A text without the places of its nodes, which do not matter for a run."""
    return text[:find_pins_start(text)].rstrip()


def say_when(moment):
    then = time.localtime(moment)
    is_today = then[:3] == time.localtime()[:3]
    return time.strftime("%H:%M" if is_today else "%d %b, %H:%M", then)


class Trying(QObject):
    def __init__(self, folder, buffers, wiring, bench, memory, say):
        super().__init__(bench)
        self.folder, self.buffers, self.wiring, self.bench, self.memory = folder, buffers, wiring, bench, memory
        self.say = say
        self.file = None    # Whose words are on the bench.
        self.dictated = ""  # Words from a dictation. They are kept only where GRUVE keeps them.
        self.runner = Runner(self)
        self.runner.heard.connect(self.hear)
        self.runner.ended.connect(lambda: bench.show_running(False))
        self.redraw = QTimer(self, singleShot=True, interval=REDRAW)
        self.redraw.timeout.connect(self.show)
        bench.run_wanted.connect(self.run)
        bench.stop_wanted.connect(self.stop)
        self.clear()

    def clear(self):
        """Forget the last run."""
        self.runner.stop()
        self.events, self.effects, self.printed, self.done = {}, [], [], None
        self.texts = {}  # What each file said that the run used.
        self.is_stale, self.note = False, ""

    # The words ----------------------------------------------------------------------------

    def take_words(self):
        """Show the words that were tried with this file last. Without any, the ones from before stay."""
        file = self.wiring.trail[0].file if self.wiring.trail else None
        if file and file != self.file:
            self.keep_words()
            self.file = file
            if file in self.memory.words:
                self.bench.words.setPlainText(self.memory.words[file])
            self.clear()

    def keep_words(self):
        words = self.bench.words.toPlainText()
        if self.file and words != self.dictated:
            self.memory.words[self.file] = words

    def follow_moves(self, move):
        self.file = self.file and (move(self.file) or self.file)

    # Running ------------------------------------------------------------------------------

    def run(self):
        """Try the words with every text as it is on the screen, saved or not."""
        if self.wiring.graph:
            self.buffers.settle(self._start)
        else:
            self.say("Open a post-processor first. Then these words can go through it.", is_bad=True)

    def _start(self):
        root = self.wiring.trail[0]
        self.clear()
        self.keep_words()
        self.texts = {path: self.read_code(path) for path in self.find_used(root.file)}
        self.note = "Running…"
        self.runner.start({"home": str(self.folder.home), "file": root.file, "function": root.graph,
                           "words": self.bench.words.toPlainText(), "drafts": dict(self.folder.drafts)})
        self.bench.show_running(True)
        self.show()

    def stop(self):
        if self.runner.is_running:
            self.runner.stop()
            self.note = "Stopped."
            for id, event in self.events.items():
                if event["state"] == "running":
                    self.events[id] = {**event, "state": "cancelled"}
            self.show()

    def hear(self, event):
        kind = event["event"]
        if kind == "node":
            self.events[event["node"]] = event
        elif kind == "done":
            self.done = event
            self.note = f"Failed after {event['ms']} ms." if event["state"] == "failed" \
                else f"Took {event['ms']} ms. Nothing was really pasted or written."
        else:
            (self.effects if kind == "effect" else self.printed).append(event)
        if not self.redraw.isActive():
            self.redraw.start()

    # Showing ------------------------------------------------------------------------------

    def show_last(self, last):
        """Show what a dictation did, from take.keep. Its words can be tried again right away."""
        self.keep_words()
        self.clear()
        self.dictated = last["words"]
        self.bench.words.setPlainText(last["words"])
        self.texts = {path: find_code(buffer.disk) for path, buffer in self.buffers.open_ones.items() if buffer.is_ours}
        self.texts |= {path: find_code(text) for path, text in last["texts"].items()}
        for event in last["events"]:
            self.hear(event)
        self.note = f"Your last dictation, {say_when(last['when'])}. " + (
            f"It failed after {self.done['ms']} ms." if self.done["state"] == "failed" else
            f"It took {self.done['ms']} ms.")
        self.check()
        self.show()

    def check(self):
        """Find out whether the results still belong to the texts as they are now."""
        if self.events or self.done:
            self.is_stale = any(self.read_code(path) != code for path, code in self.texts.items())

    def find_used(self, path):
        """Everything that a run of this file may read: what it imports, and the texts of prompts."""
        modules = self.folder.find_imported(path)
        prompts = [links.find_paths(module, ["prompt"]) for module in modules.values() if module]
        return {*modules}.union(*prompts)

    def read_code(self, path):
        try:
            return find_code(self.folder.read(path))
        except (OSError, UnicodeDecodeError):
            return None  # It is gone.

    def show(self):
        wiring = self.wiring
        wiring.show_results(self.events, is_stale=self.is_stale)
        rows = make_rows(wiring.graph, wiring.prefix, self.events, self.effects, self.printed, self.done) \
            if wiring.graph else []
        note = "These results are from before the last change." if self.is_stale and rows else self.note
        self.bench.show_rows(rows, note, is_stale=self.is_stale)
        self.bench.mark(wiring.canvas.selection[-1] if wiring.canvas.selection else None)
