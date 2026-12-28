"""What the window remembers until it is opened again, for each folder that was edited."""
import json
import sys

from gruve.core import paths
from gruve.nodes.folder import write_text

FOLDERS = 10  # So many are remembered.


class Memory:
    """The words that you tried are in here, so only you can read the file."""

    def __init__(self, home):
        self.place = paths.state_home() / "gruve-nodes" / "state.json"
        self.home = str(home)
        try:
            self.others = json.loads(self.place.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            self.others = {}
        self.mine = self.others.pop(self.home, {})
        self.words = self.mine.get("words", {})  # By the path of the file that they were tried with.

    def get(self, key, default=None):
        return self.mine.get(key, default)

    def follow_moves(self, move):
        """Files have other paths now. `move` gives the new one, or None."""
        self.words = {move(path) or path: words for path, words in self.words.items()}

    def save(self, **facts):
        others = dict([*self.others.items()][1 - FOLDERS:])
        known = {**others, self.home: {**self.mine, **facts, "words": self.words}}
        try:
            self.place.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
            if not self.place.exists():
                self.place.touch(mode=0o600)
            write_text(self.place, json.dumps(known, ensure_ascii=False, indent=1))
        except OSError as error:
            print(f"The window could not be remembered: {error}", file=sys.stderr)
