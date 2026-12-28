"""One open graph file, and every change the canvas can make to it.

The text of the file is the only state. A change on the canvas is made to the list of nodes read
from the text, written back into the text and read again, so the canvas can never show an edge the
source does not have. A change that the source would not accept is refused and nothing happens.
"""
import ast
import re

from ...shape.post.folders import GATES, Spec, in_order, rewrite, would_loop
from ...shape.post.wiring import unused_name

# A new node is named for what leaves it, as the edge is what the name stands for.
VALUE_NAMES = {
    'tidy': 'words', 'strip_fillers': 'plain', 'sentences': 'prose', 'replace': 'replaced', 'prefix': 'led',
    'suffix': 'ended', 'lower': 'small', 'upper': 'loud', 'rewrite': 'rewritten', 'ask': 'asked',
    'judge': 'kind', 'score': 'scored', 'when': 'passed', 'branch': 'split', 'best': 'chosen',
    'paste': 'pasted', 'type_out': 'typed', 'copy': 'copied', 'speak': 'spoken', 'log': 'logged',
    'notify': 'shown', 'command': 'ran', 'same': 'point', 'tap': 'seen',
}
# How a node that needs arguments is first written, so that it runs before anything is filled in.
STARTING_TEXT = {
    'replace': 'replace("old", "new")', 'prefix': 'prefix("")', 'suffix': 'suffix("")',
    'rewrite': 'rewrite(Model("anthropic/claude-haiku-5-5"))',
    'ask': 'ask("What is this about?")', 'judge': 'judge("What is this?", ("yes", "no"))',
    'score': 'score("Is this clear?")', 'when': 'when(lambda envelope: True)',
    'branch': 'branch(lambda envelope: True)', 'log': 'log("~/dictation.log")',
    'command': 'command("cat")', 'tap': 'tap(print)',
}
_NAME = re.compile(r'[A-Za-z_]\w*')


class Refused(Exception):
    """A change the graph cannot take, with the reason to show."""


class Document:
    def __init__(self, home, path):
        self.home, self.path = home, path
        self.saved = path.read_text(encoding='utf-8')
        self.past, self.future = [], []
        self._take(self.saved)

    def _take(self, text):
        self.text = text
        self.loaded = self.home.load(self.path, text)
        self.specs = self.loaded.specs()
        self.result = self.loaded.result
        self.layout = dict(self.loaded.layout)

    # What the window asks.

    @property
    def unsaved(self):
        return self.text != self.saved

    @property
    def read_only(self):
        return self.home.read_only(self.path)

    @property
    def graph(self):
        return self.loaded.graph

    @property
    def problems(self):
        return self.loaded.problems

    def spec(self, name):
        found = next((spec for spec in self.specs if spec.name == name), None)
        if found is None:
            raise Refused(f'There is no node called {name}')
        return found

    def placed(self, name):
        return next((placed for placed in self.graph.placed if placed.name == name), None) if self.graph else None

    def outputs(self, name):
        placed = self.placed(name)
        return placed.node.outputs if placed else ()

    def feeds(self, name):
        """The names of the nodes that `name` feeds."""
        return [spec.name for spec in self.specs if any(source == name for source, _ in spec.inputs)]

    # Text from the editor.

    def set_text(self, text):
        """Take what was typed. A graph with mistakes is kept, and shows them."""
        if text != self.text:
            self.past.append(self.text)
            self.future.clear()
            self._take(text)

    def save(self):
        if self.read_only:
            raise Refused('An example cannot be changed. Duplicate it to make it yours.')
        self.path.write_text(self.text, encoding='utf-8')
        self.saved = self.text
        self.home.forget()

    def reload(self):
        self.saved = self.path.read_text(encoding='utf-8')
        self._take(self.saved)

    def refresh(self):
        """Read the graph again from the same text, after a file it uses has changed."""
        self._take(self.text)

    def undo(self):
        return self._step(self.past, self.future)

    def redo(self):
        return self._step(self.future, self.past)

    def _step(self, source, other):
        if not source:
            return False
        was_saved = not self.unsaved
        other.append(self.text)
        self._take(source.pop())
        if was_saved and not self.read_only:
            self.save()
        return True

    # Changes from the canvas.

    def _change(self, specs, result=None, layout=None):
        """Write the nodes back into the text. Saved at once if nothing typed was waiting to be saved."""
        if self.loaded.graph is None:
            raise Refused('Fix the source first: ' + (str(self.problems[0]) if self.problems else 'it has no graph'))
        if self.problems:   # Only a part of the graph may have been read: writing it back would lose the rest.
            raise Refused(f'Put the source right first: {self.problems[0]}')
        if self.loaded.cannot_rewrite:
            raise Refused(self.loaded.cannot_rewrite)
        try:
            text = rewrite(self.loaded, specs, result, layout if layout is not None else self.layout)
        except ValueError as error:
            raise Refused(str(error)) from None
        loaded = self.home.load(self.path, text)
        if loaded.problems:
            raise Refused(loaded.problems[0].message)
        was_saved = not self.unsaved
        self.past.append(self.text)
        self.future.clear()
        self._take(text)
        if was_saved:
            self.save()

    def _copy(self):
        return [Spec(spec.name, spec.text, list(spec.inputs), spec.gate) for spec in self.specs]

    def _find(self, specs, name):
        found = next((spec for spec in specs if spec.name == name), None)
        if found is None:
            raise Refused(f'There is no node called {name}')
        return found

    def name_for(self, text):
        """A free name for a new node written as `text`."""
        base = _NAME.match(text.strip())
        base = base.group() if base else 'node'
        taken = {spec.name for spec in self.specs} | set(self.loaded.names) | {'heard', 'unwired'}
        return unused_name(VALUE_NAMES.get(base, base), taken)

    def add(self, text, position, source=None, output=None):
        """Place a node written as `text` at `position`, fed by `source` if one is given."""
        text = STARTING_TEXT.get(text, text)
        name = self.name_for(text)
        specs = self._copy()
        specs.append(Spec(name, text, [(source, output)] if source else []))
        self._change(specs, self.result or (name if source else None), {**self.layout, name: position})
        return name

    def remove(self, names):
        names = set(names) - {'heard'}
        specs = [spec for spec in self._copy() if spec.name not in names]
        for spec in specs:
            kept = [(source, output) for source, output in spec.inputs if source not in names]
            if len(kept) < 2 and len(kept) != len(spec.inputs) and spec.gate != 'queue':
                spec.gate = 'each'   # One edge is left: there is nothing to choose between any more.
            spec.inputs = kept
        result = None if self.result in names else self.result
        self._change(specs, result, {name: place for name, place in self.layout.items() if name not in names})

    def connect(self, source, output, target):
        if target == 'heard':
            raise Refused('Nothing can lead into heard. It is where the speech comes in.')
        specs = self._copy()
        spec = self._find(specs, target)
        if (source, output) in spec.inputs:
            raise Refused('That edge is already there')
        if source != 'heard':
            self._find(specs, source)
            if would_loop(specs, source, target):
                raise Refused('An edge cannot lead back into what feeds it')
        spec.inputs.append((source, output))
        self._change(specs, self.result)

    def disconnect(self, source, output, target):
        specs = self._copy()
        spec = self._find(specs, target)
        if (source, output) not in spec.inputs:
            raise Refused('That edge is not there')
        spec.inputs.remove((source, output))
        if len(spec.inputs) < 2 and spec.gate != 'queue':
            spec.gate = 'each'
        self._change(specs, self.result)

    def set_gate(self, name, gate):
        if gate not in GATES:
            raise Refused(f'{gate} is not a gate')
        specs = self._copy()
        self._find(specs, name).gate = gate
        self._change(specs, self.result)

    def set_node_text(self, name, text):
        text = text.strip()
        try:
            ast.parse(text, mode='eval')
        except SyntaxError as error:
            raise Refused(f'That is not Python: {error.msg}') from None
        specs = self._copy()
        self._find(specs, name).text = text
        self._change(specs, self.result)

    def rename(self, old, new):
        new = new.strip()
        if new == old:
            return
        if not new.isidentifier() or new in ('heard', 'unwired'):
            raise Refused(f'{new!r} cannot be a name. Use letters, digits and _.')
        if any(spec.name == new for spec in self.specs):
            raise Refused(f'There is already a node called {new}')
        if new in self.loaded.names:
            raise Refused(f'{new} is already the name of a node you can place. Choose another.')
        specs = self._copy()
        for spec in specs:
            spec.name = new if spec.name == old else spec.name
            spec.inputs = [(new if source == old else source, output) for source, output in spec.inputs]
        layout = {(new if name == old else name): place for name, place in self.layout.items()}
        self._change(specs, new if self.result == old else self.result, layout)

    def set_result(self, name):
        self._find(self.specs, name)
        self._change(self._copy(), name)

    def move(self, places):
        """Put nodes at new positions: {name: (x, y)}. Only the layout line of the text changes."""
        layout = {**self.layout, **{name: (round(x), round(y)) for name, (x, y) in places.items()}}
        if layout == self.layout:
            return
        if self.loaded.graph is None or self.loaded.span is None or self.read_only:
            self.layout = layout  # Kept for as long as the graph is open.
            return
        was_saved = not self.unsaved
        self.text = _with_layout(self.text, layout)
        self.loaded.text = self.text
        self.layout = layout
        if was_saved:
            self.save()

    def order(self):
        return [spec.name for spec in in_order(self.specs)]


def _with_layout(text, layout):
    """The text with only its layout line replaced, for a graph the canvas may not rewrite."""
    lines = [line for line in text.rstrip('\n').split('\n') if not line.startswith('# layout:')]
    while lines and not lines[-1].strip():
        lines.pop()
    places = ' '.join(f'{name}={int(x)},{int(y)}' for name, (x, y) in layout.items())
    return '\n'.join(lines) + f'\n\n# layout: {places}\n'
