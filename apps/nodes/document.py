"""One open file: its text, what is drawn from it, and every earlier version to go back to.

A change on the canvas and a change in the editor are the same thing, a new text. So there is one
undo for both, and nothing can say one thing on the canvas and another in the file.
"""
import ast
from dataclasses import dataclass, field

from PySide6.QtCore import QObject, Signal

from ...shape.nodes import tuples
from ...shape.nodes.loading import ENDINGS, CannotLoad
from ...shape.nodes.shelf import LIBRARY

MOST = 400  # Versions to keep.


@dataclass(frozen=True)
class Version:
    text: str
    places: dict = field(default_factory=dict)  # {node: {part: (x, y)}}, only for the canvas.


class Document(QObject):
    changed = Signal()   # The text, or where something stands.
    reshaped = Signal()  # The text, from anywhere but the editor.
    saved = Signal()

    def __init__(self, shelf, path, parent=None):
        super().__init__(parent)
        self.shelf, self.path = shelf, path
        self.is_library = path.is_relative_to(LIBRARY)
        self.key = str(path.relative_to(LIBRARY.parent if self.is_library else shelf.home))
        text = shelf.text(path)
        known = shelf.recall('positions')
        places = {key.partition(':')[2]: {id: tuple(place) for id, place in value.items()}
                  for key, value in known.items() if key.partition(':')[0] == self.key}
        self.versions, self.now = [Version(text, places)], 0
        self.saved_text = text

    @property
    def text(self):
        return self.versions[self.now].text

    @property
    def is_changed(self):
        return self.text != self.saved_text

    @property
    def is_drawable(self):
        """Whether the canvas can change it. It writes Python, and shows Coconut and Hy as they are."""
        return self.path.suffix == '.py' and not self.is_library

    @property
    def problem(self):
        """Why the text cannot be read as code, or ''."""
        if self.path.suffix not in ENDINGS:
            return ''
        try:
            ast.parse(self.shelf.python(self.path))
            return ''
        except SyntaxError as problem:
            return f'Line {problem.lineno}: {problem.msg}'
        except (CannotLoad, OSError, UnicodeError) as problem:
            return str(problem)

    def find_face(self, name):
        return self.shelf.true_face(self.shelf.names(self.path).get(name))

    def places(self, name):
        return self.versions[self.now].places.get(name, {})

    def draw(self, name):
        """The drawing of a node, or None if it is code or cannot be read."""
        try:
            return self.shelf.draw(self.path, name)
        except (SyntaxError, CannotLoad):
            return None

    def _put(self, version, is_typed=False):
        del self.versions[self.now + 1:]
        self.versions.append(version)
        del self.versions[:-MOST]
        self.now = len(self.versions) - 1
        self._tell(is_typed)

    def keep_draft(self):
        """Let what is open count as what the file says, for the nodes that others see and for a run."""
        # Coconut and Hy are turned into Python first, which takes too long for every key. They count once saved.
        if self.is_changed and self.path.suffix not in ('.coco', '.hy'):
            self.shelf.drafts[self.path] = self.text
        else:
            self.shelf.drafts.pop(self.path, None)

    def _tell(self, is_typed=False):
        self.keep_draft()
        if not is_typed:
            self.reshaped.emit()
        self.changed.emit()

    def type(self, text):
        """The text as it was typed in the editor."""
        if text != self.text:
            self._put(Version(text, self.versions[self.now].places), is_typed=True)

    def replace(self, text, places=None):
        if self.is_library:
            raise tuples.CannotDraw('This belongs to GRUVE. Copy it to your folder to change it')
        if self.path.suffix in ('.coco', '.hy') and text != self.text:
            raise tuples.CannotDraw(f'The canvas writes Python. Change {self.path.name} in its code')
        if text != self.text or places is not None:
            self._put(Version(text, self.versions[self.now].places if places is None else places))

    def change(self, name, drawing, source=None, places=None):
        """Write a changed drawing. Parts can get other names by that, and their places go with them."""
        before = [part.id for part in tuples.sort_parts(drawing.parts)]
        text = tuples.write_drawing(self.text if source is None else source, drawing, self.find_face)
        ast.parse(text)
        places = {**self.places(name), **(places or {})}
        after = tuples.read_drawing(text, name, self.find_face)
        names = dict(zip(before, [part.id for part in after.parts])) if len(before) == len(after.parts) else {}
        kept = {names.get(id, id): place for id, place in places.items()}
        self.replace(text, {**self.versions[self.now].places, name: kept})
        return names

    def place(self, name, places):
        """Put parts somewhere else. The text stays as it is."""
        everywhere = self.versions[self.now].places
        new = {**everywhere, name: {**everywhere.get(name, {}), **places}}
        if new != everywhere:
            self._put(Version(self.text, new))
            self._keep_places()

    def _keep_places(self):
        if self.is_library or self.is_changed:
            return  # They are kept together with the text that they belong to.
        known = {
            key: value for key, value in self.shelf.recall('positions').items() if key.partition(':')[0] != self.key
        }
        known |= {f'{self.key}:{name}': {id: [round(x), round(y)] for id, (x, y) in places.items()}
                  for name, places in self.versions[self.now].places.items() if places}
        self.shelf.remember('positions', known)

    @property
    def can_undo(self):
        return self.now > 0

    @property
    def can_redo(self):
        return self.now < len(self.versions) - 1

    def undo(self, step=-1):
        if 0 <= self.now + step < len(self.versions):
            self.now += step
            self._tell()

    def reload(self):
        """Take over what another program wrote, as one step that can be undone."""
        self.saved_text = self.path.read_bytes().decode('utf-8')
        self._put(Version(self.saved_text, self.versions[self.now].places))

    def save(self):
        self.shelf.write(self.path, self.text)
        self.saved_text = self.text
        self._keep_places()
        self.saved.emit()
        self.changed.emit()

    def has_moved_on_disk(self):
        """Whether another program changed the file since it was read here."""
        try:
            return self.path.read_bytes().decode('utf-8') != self.saved_text
        except (OSError, UnicodeError):
            return True
