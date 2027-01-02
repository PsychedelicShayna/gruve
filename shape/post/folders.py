"""Post-processors as they are on disk: Python files in a folder, and nothing hidden.

    post/                    the home
    ├── system-prompt.md     a prompt every post-processor here and below may use
    ├── house_style.py       nodes every post-processor here and below may use
    ├── cleanup.py           a post-processor: its own functions, then the tuple of its nodes
    └── work/
        └── tickets.py       another one. It also sees house_style.py and the prompt above it

A Python file that ends with an expression, the tuple of its nodes, is a post-processor, and its
name is the name of the file. Every other Python file gives nodes: each of its top-level functions.
A folder is only a folder. A name is looked for in the file itself, then in the other files of its
folder, then in each folder above up to the home, then in the prelude. So a function is shared by
moving it into a file of its own, and nothing has to be imported.
"""
import ast
from dataclasses import dataclass, field
from io import StringIO
from pathlib import Path
import re
import shutil
import time
import tokenize
import traceback

from . import prelude
from .naming import name_from_source
from .running import run_inside
from .wiring import GATES, Board, Edge, Node, graph_from, unused_name

EXAMPLES = Path(__file__).resolve().parent / 'examples'
_LAYOUT = re.compile(r'^# layout:(.*)$', re.M)
_PLACE = re.compile(r'(\w+)=(-?\d+),(-?\d+)')
_DEFINED = re.compile(r'^(?:(?:async\s+)?def|class)\s+(\w+)|^(\w+)\s*=', re.M)   # Names a file gives, read without parsing it.
NEW_GRAPH = '"""What this post-processor does with what you said."""\n\n(\n    pasted := heard | paste,\n)\n'
NEW_NODE = 'def {name}(text):\n    """What this node does."""\n    return text\n'


@dataclass
class Problem:
    path: Path
    line: int | None
    message: str
    gives: frozenset = frozenset()   # The names a file that could not be read would have given.

    def __str__(self):
        return f'{self.path.name}{f":{self.line}" if self.line else ""}  {self.message}'


@dataclass
class Spec:
    """One placed node as the canvas edits it: plain names and text, nothing live."""
    name: str
    text: str                # The node as written: tidy, or rewrite(Model("…")).
    inputs: list = field(default_factory=list)  # (name of the node or 'heard', output or None)
    gate: str = 'each'


@dataclass
class Loaded:
    """A graph file after running it: the graph, or why there is none."""
    path: Path
    text: str
    graph: object = None
    problems: list = field(default_factory=list)
    beside: list = field(default_factory=list)  # Mistakes in files beside this one that it does not use. It runs.
    span: tuple | None = None   # First and last line of the tuple in the text.
    layout: dict = field(default_factory=dict)
    cannot_rewrite: str = ''    # Why the canvas may not change the edges, if it may not.
    names: dict = field(default_factory=dict)  # Every name the file could use, and what it is.

    def specs(self):
        return [Spec(placed.name, placed.text or repr(placed.node),
                     [(edge.placed.name if edge.placed else 'heard', edge.output) for edge in placed.inputs],
                     placed.gate) for placed in self.graph.placed] if self.graph else []

    @property
    def result(self):
        return self.graph.result.name if self.graph and self.graph.result else None


class Inside(Node):
    """A post-processor in another file, placed as a node. It is read when it is first needed."""

    def __init__(self, home, path, name):
        super().__init__(self._run, name=name, kind='graph', origin=(path, 1))
        self.home, self.path = home, path
        self.takes_text = False
        try:
            self.__doc__ = ast.get_docstring(ast.parse(path.read_text(encoding='utf-8')))
        except (OSError, SyntaxError, ValueError):
            self.__doc__ = None

    @property
    def graph(self):
        loaded = self.home.load(self.path)
        if loaded.graph is None or loaded.problems:
            raise RuntimeError(f'{self.name}: {loaded.problems[0].message if loaded.problems else "no graph"}')
        return loaded.graph

    def _run(self, envelope):
        return run_inside(self.graph, envelope)


def is_graph_text(text):
    try:
        body = ast.parse(text).body
    except (SyntaxError, ValueError):
        return False
    return bool(body) and isinstance(body[-1], ast.Expr) and not (len(body) == 1 and _is_docstring(body[0]))


def _is_docstring(statement):
    return (isinstance(statement, ast.Expr) and isinstance(statement.value, ast.Constant)
            and isinstance(statement.value.value, str))


def functions_in(text):
    """{name: (first, last) line} of every top-level function and class in the text, decorators included."""
    try:
        body = ast.parse(text).body
    except (SyntaxError, ValueError):
        return {}
    return {statement.name: (min([statement.lineno, *(mark.lineno for mark in statement.decorator_list)]),
                             statement.end_lineno)
            for statement in body if isinstance(statement, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))}


def function_lines(text, name):
    """(first, last) line of the top-level function `name` in the text, or None."""
    return functions_in(text).get(name)


def read_layout(text):
    found = _LAYOUT.findall(text)
    return {name: (int(x), int(y)) for name, x, y in _PLACE.findall(found[-1])} if found else {}


def in_order(specs):
    """The specs so that each comes after what feeds it, otherwise in the order given."""
    known = {spec.name for spec in specs}
    done, ordered, left = {'heard'}, [], list(specs)
    while left:
        ready = next((spec for spec in left
                      if all(source in done or source not in known for source, _ in spec.inputs)), None)
        if ready is None:
            raise ValueError('An edge cannot lead back into what feeds it')
        left.remove(ready)
        ordered.append(ready)
        done.add(ready.name)
    return ordered


def would_loop(specs, source, target):
    """Whether an edge from `source` into `target` would feed `target` with its own output."""
    feeds = {spec.name: [name for name, _ in spec.inputs] for spec in specs}
    seen, todo = set(), [source]
    while todo:
        name = todo.pop()
        if name == target:
            return True
        if name not in seen:
            seen.add(name)
            todo.extend(feeds.get(name, ()))
    return False


def write_wiring(specs, result=None):
    """The tuple of a graph as source text, one bound name for each node."""
    ordered = in_order(specs)
    width = max((len(spec.name) for spec in ordered), default=0)
    lines = ['(']
    for spec in ordered:
        edges = [name + (f'.{output}' if output else '') for name, output in spec.inputs]
        if not edges:
            feed = 'unwired'
        elif len(edges) == 1 and spec.gate == 'each':
            feed = edges[0]
        else:
            feed = f'{spec.gate}({", ".join(edges)})'
        lines.append(f'    {spec.name:<{width}} := {feed} | {spec.text},')
    if not ordered:
        lines.append('    heard,')
    elif result and result != ordered[-1].name and any(spec.name == result for spec in ordered):
        lines.append(f'    {result},')
    lines.append(')')
    return lines


def rewrite(loaded, specs, result, layout, above=()):
    """The text of a graph file with its tuple and its layout line replaced.

    `above` is put in front of the tuple as it is: the lines of a function the file is to get.
    """
    lines = loaded.text.split('\n')
    first, last = loaded.span
    head = lines[:first - 1]
    if above:
        while head and not head[-1].strip():
            head.pop()
        head += ['', ''] * bool(head) + list(above) + ['', '']
    after = [line for line in lines[last:] if not line.startswith('# layout:')]
    while after and not after[-1].strip():
        after.pop()
    places = ' '.join(f'{name}={int(x)},{int(y)}' for name, (x, y) in layout.items()
                      if name == 'heard' or any(spec.name == name for spec in specs))
    text = '\n'.join(head + write_wiring(specs, result) + after)
    return text.rstrip('\n') + (f'\n\n# layout: {places}\n' if places else '\n')


class Home:
    """The folder of the user's post-processors."""

    def __init__(self, root):
        self.root = Path(root).resolve()  # One spelling for each file.
        self._nodes, self._graphs, self._loading = {}, {}, []

    def ensure(self):
        self.root.mkdir(parents=True, exist_ok=True)

    def shown(self, path):
        """The path as the user knows it: from the home on."""
        path = Path(path).resolve()
        return path.relative_to(self.root).as_posix() if self.root in path.parents else str(path)

    def folders_above(self, folder):
        """The home, then each folder down to `folder`. Only `folder` if it is not in the home."""
        folder = Path(folder).resolve()
        if folder != self.root and self.root not in folder.parents:
            return [folder]
        parts = folder.relative_to(self.root).parts
        return [self.root.joinpath(*parts[:count]) for count in range(len(parts) + 1)]

    # What a file is.

    def is_graph(self, path):
        """Whether the file is a post-processor: Python that ends with the tuple of its nodes."""
        path = Path(path)
        try:
            return path.suffix == '.py' and path.is_file() and is_graph_text(path.read_text('utf-8'))
        except (OSError, ValueError):
            return False

    def kind(self, path):
        """folder, graph, python, text or other: what the row of a file is drawn as."""
        path = Path(path)
        if path.is_dir():
            return 'folder'
        if path.suffix == '.py':
            return 'graph' if self.is_graph(path) else 'python'
        return 'text' if path.suffix in ('.md', '.txt') else 'other'

    def name_of(self, path):
        """The name a post-processor has in other graphs: the name of its file."""
        return unused_name(Path(path).stem, ())

    def post_processors(self):
        """Every post-processor in the home, the one changed last first."""
        found = [entry for entry in self.root.rglob('*.py') if self.root.is_dir()
                 and not any(part.startswith('.') for part in entry.relative_to(self.root).parts)
                 and self.is_graph(entry)]
        return sorted(found, key=lambda entry: -entry.stat().st_mtime_ns)

    # Names.

    def nodes_in(self, path):
        """The nodes a plain Python file gives: (name -> Node, problems)."""
        path = Path(path)
        try:
            info = path.stat()
            text = path.read_text(encoding='utf-8')
        except (OSError, ValueError) as error:
            return {}, [Problem(path, None, str(error))]
        key = (info.st_mtime_ns, info.st_size)
        if self._nodes.get(path, (None,))[0] == key:
            return self._nodes[path][1:]
        nodes, problems = {}, []
        try:
            tree = ast.parse(text, str(path))
            public = _make_functions_nodes(tree)
            names = self._prelude(path)
            exec(compile(tree, str(path), 'exec'), names)
            for name, value in names.items():
                if isinstance(value, Node) and not name.startswith('_') and (
                        name in public or getattr(prelude, name, None) is not value):
                    nodes[name] = value
        except Exception as error:
            problems.append(Problem(path, _line_in(error, path), f'{type(error).__name__}: {error}',
                                    frozenset(name for found in _DEFINED.findall(text) for name in found if name)))
        self._nodes[path] = (key, nodes, problems)
        return nodes, problems

    def _prelude(self, path):
        names = {name: getattr(prelude, name) for name in prelude.__all__}
        names['__name__'] = '__post__'
        names['__file__'] = str(path)
        names['__node__'] = _node_from(path)
        names['asset'] = self._asset_for(path)
        return names

    def _asset_for(self, path):
        places = self.folders_above(path.parent)[::-1]

        def asset(name):
            for place in places:
                if (place / name).is_file():
                    return (place / name).read_text(encoding='utf-8')
            raise FileNotFoundError(f'No file named {name} beside {path.name} or in a folder above it')
        asset.__doc__ = prelude.asset.__doc__
        return asset

    def assets(self, folder):
        """The names of the text files a file in `folder` can read with asset(), nearest first."""
        found = []
        for place in self.folders_above(folder)[::-1]:
            found += sorted(entry.name for entry in place.iterdir()
                            if entry.is_file() and entry.suffix in ('.md', '.txt'))
        return list(dict.fromkeys(found))

    def scope(self, folder, skip=None):
        """Every name a file in `folder` starts with, and the problems found while reading them."""
        names, problems = {name: getattr(prelude, name) for name in prelude.__all__}, []
        for place in self.folders_above(folder):
            for entry in sorted(place.glob('*.py')):
                if entry.name.startswith('.') or not entry.is_file():
                    continue
                if self.is_graph(entry):
                    if skip is None or entry.resolve() != Path(skip).resolve():
                        names[self.name_of(entry)] = Inside(self, entry, self.name_of(entry))
                else:
                    nodes, found = self.nodes_in(entry)
                    names.update(nodes)
                    problems.extend(found)
        return names, problems

    # Graphs.

    def load(self, path, text=None):
        """Run a graph file to learn its graph. `text` is used instead of what is on disk."""
        path = Path(path)
        key = None
        if text is None:
            try:
                info = path.stat()
                text = path.read_text(encoding='utf-8')
            except (OSError, ValueError) as error:
                return Loaded(path, '', problems=[Problem(path, None, str(error))])
            key = (info.st_mtime_ns, info.st_size)
            if self._graphs.get(path, (None,))[0] == key:
                return self._graphs[path][1]
        loaded = self._load(path, text)
        if key is not None:
            self._graphs[path] = (key, loaded)
        return loaded

    def forget(self):
        """Read every file again on its next use."""
        self._nodes.clear()
        self._graphs.clear()

    def _load(self, path, text):
        loaded = Loaded(path, text, layout=read_layout(text))
        try:
            tree = ast.parse(text, str(path))
        except SyntaxError as error:
            loaded.problems.append(Problem(path, error.lineno, f'SyntaxError: {error.msg}'))
            return loaded
        if not tree.body or not isinstance(tree.body[-1], ast.Expr) or (
                len(tree.body) == 1 and _is_docstring(tree.body[0])):
            loaded.problems.append(Problem(path, None, 'A post-processor ends with the tuple of its nodes: ( heard | paste, )'))
            return loaded
        last = tree.body[-1]
        loaded.span = (last.lineno, last.end_lineno)
        is_tuple = isinstance(last.value, ast.Tuple)
        odd_line = _line_the_canvas_cannot_write(last.value) if is_tuple else None
        tree.body[-1] = ast.copy_location(
            ast.Assign([ast.Name('__wiring__', ast.Store())], last.value), last)
        _make_functions_nodes(tree)
        ast.fix_missing_locations(tree)
        if path.resolve() in self._loading:
            loaded.problems.append(Problem(path, None, f'{self.name_of(path)} is placed inside itself'))
            return loaded
        board = Board()
        names, found = self.scope(path.parent, skip=path)
        # A file beside this one that cannot be read holds this one up only if a name it would have
        # given is used here. Otherwise one unfinished file would stop every post-processor around it.
        used = {part.id for part in ast.walk(tree) if isinstance(part, ast.Name)}
        for problem in found:
            (loaded.problems if problem.gives & used else loaded.beside).append(problem)
        names.update(self._prelude(path), heard=board.heard, unwired=board.unwired)
        in_scope = set(names)
        self._loading.append(path.resolve())
        try:
            exec(compile(tree, str(path), 'exec'), names)
        except Exception as error:
            loaded.problems.append(Problem(path, _line_in(error, path), f'{type(error).__name__}: {error}'))
        finally:
            self._loading.pop()
        name_from_source(board.placed, {str(path): text})
        for name, value in names.items():
            if isinstance(value, Edge) and value.placed is not None and value.output is None:
                value.placed.name = value.placed.name or name
        wiring = names.get('__wiring__')
        last_edge = wiring[-1] if isinstance(wiring, (tuple, list)) and wiring else wiring
        in_scope.update(name for name, value in names.items() if isinstance(value, Node))
        loaded.graph = graph_from(board, self.name_of(path), last_edge, ast.get_docstring(tree), (path, 1), in_scope)
        loaded.names = names
        loaded.cannot_rewrite = self._why_not_rewritable(loaded, board, is_tuple, odd_line)
        if last.col_offset:
            loaded.cannot_rewrite = 'Start the wiring on its own line to edit it on the canvas.'
        return loaded

    def _why_not_rewritable(self, loaded, board, is_tuple, odd_line=None):
        if not is_tuple:
            return 'The file does not end with a tuple of nodes. Change its edges in the source.'
        first, last = loaded.span
        # The canvas replaces whole lines. Do not discard annotations when rewriting the tuple.
        for token in tokenize.generate_tokens(StringIO(loaded.text).readline):
            if token.type == tokenize.COMMENT and first <= token.start[0] <= last:
                return (f'Line {token.start[0]} has a comment. Edit in Source, or move the comment '
                        'above the wiring to edit on the canvas.')
        seen = set()
        for placed in board.placed:
            where = placed.where
            if (where is None or where.file != str(loaded.path) or not first <= where.line <= last
                    or not placed.text or where in seen):
                return 'These edges are made by code the canvas cannot rewrite. Change them in the source.'
            seen.add(where)
        if odd_line:
            # The canvas writes the edges it saw when the file ran. Python that decides them would be lost.
            return (f'Line {odd_line} wires the graph with Python the canvas cannot write back. '
                    'Change the graph in the source.')
        return ''

    # Changing files.

    def trash(self, path):
        """Move a file or folder out of the way, into .trash of the home."""
        path = Path(path)
        bin_ = self.root / '.trash'
        bin_.mkdir(exist_ok=True)
        shutil.move(str(path), str(bin_ / f'{time.strftime("%Y%m%d-%H%M%S")}-{path.name}'))
        self.forget()

    def move(self, path, folder):
        path, folder = Path(path), Path(folder)
        target = folder / path.name
        if target.exists():
            raise FileExistsError(f'{folder.name} already has {path.name}')
        if folder.resolve() == path.resolve() or path.resolve() in folder.resolve().parents:
            raise ValueError('A folder cannot be moved into itself')
        shutil.move(str(path), str(target))
        self.forget()
        return target

    def duplicate(self, entry, folder=None):
        """Copy a file or folder under a name that is free, by default beside the original."""
        entry = Path(entry)
        folder = Path(folder or entry.parent)
        taken = {path.stem for path in folder.iterdir()}
        target = folder / (unused_name(entry.stem, taken) + entry.suffix)
        (shutil.copytree if entry.is_dir() else shutil.copy)(entry, target)
        self.forget()
        return target


def _line_the_canvas_cannot_write(wiring):
    """The line of the first part of the tuple that is not in a shape the canvas writes, or None.

    The canvas writes `name := edge | node`, where an edge is `heard`, `unwired`, a name bound in the
    tuple, one of its outputs, or a gate of those. Anything else on the edge side is Python that
    decides the wiring, and writing back the edges that were seen would silently drop it. The node
    side is kept as it is written, whatever it is.
    """
    bound = {'heard', 'unwired'} | {part.target.id for part in ast.walk(wiring) if isinstance(part, ast.NamedExpr)}

    def odd(edge):
        if isinstance(edge, ast.NamedExpr):
            return odd(edge.value)
        if isinstance(edge, ast.BinOp) and isinstance(edge.op, ast.BitOr):
            return odd(edge.left)
        if isinstance(edge, ast.Attribute):
            edge = edge.value
        if isinstance(edge, ast.Name):
            return None if edge.id in bound else edge.lineno
        if isinstance(edge, ast.Call) and isinstance(edge.func, ast.Name) and edge.func.id in GATES and not edge.keywords:
            return next(filter(None, map(odd, edge.args)), None)
        return edge.lineno
    return next(filter(None, map(odd, wiring.elts)), None)


def _make_functions_nodes(tree):
    """Wrap each public top-level function so that it can be placed and given arguments like any node."""
    public = set()
    for statement in tree.body:
        if isinstance(statement, ast.FunctionDef) and not statement.name.startswith('_'):
            mark = ast.Name('__node__', ast.Load())
            statement.decorator_list.append(ast.copy_location(mark, statement))
            public.add(statement.name)
    return public


def _node_from(path):
    def make(fn):
        if isinstance(fn, Node):
            return fn
        return Node(fn, origin=(path, fn.__code__.co_firstlineno))
    return make


def _line_in(error, path):
    if isinstance(error, SyntaxError):
        return error.lineno
    line = None
    for frame in traceback.extract_tb(error.__traceback__):
        if frame.filename == str(path):
            line = frame.lineno
    return line


__all__ = ['EXAMPLES', 'GATES', 'Home', 'Loaded', 'Problem', 'Spec', 'function_lines', 'functions_in', 'in_order', 'rewrite',
           'would_loop', 'write_wiring']
