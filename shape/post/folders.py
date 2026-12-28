"""Post-processors as they are on disk: folders, Python files and nothing hidden.

    post/                    the home
    ├── system-prompt.md     a prompt every post-processor below may use
    ├── house_style.py       nodes every post-processor below may use
    ├── quick.py             a post-processor in one file
    └── careful/             a post-processor with files of its own
        ├── graph.py         its edges, one tuple
        └── second_look.py   a node only this one sees

A Python file is a graph if it ends with an expression, the tuple of its nodes. Every other Python
file gives nodes: each of its top-level functions. A name is looked for in the file itself, then in
its folder, then in each folder above up to the home, then in the prelude. So a file is shared by
moving it up one folder, and nothing has to be imported.
"""
import ast
from dataclasses import dataclass, field
from pathlib import Path
import re
import shutil
import time
import traceback

from . import prelude
from .naming import name_from_source
from .running import run_inside
from .wiring import GATES, Board, Edge, Node, graph_from, unused_name

GRAPH_FILE = 'graph.py'
EXAMPLES = Path(__file__).resolve().parent / 'examples'
_LAYOUT = re.compile(r'^# layout:(.*)$', re.M)
_PLACE = re.compile(r'(\w+)=(-?\d+),(-?\d+)')
NEW_GRAPH = '"""What this post-processor does with what you said."""\n\n(\n    pasted := heard | paste,\n)\n'
NEW_NODE = 'def {name}(text):\n    """What this node does."""\n    return text\n'


@dataclass
class Problem:
    path: Path
    line: int | None
    message: str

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
    """A graph in another file, placed as a node. It is read when it is first needed."""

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


def rewrite(loaded, specs, result, layout):
    """The text of a graph file with its tuple and its layout line replaced."""
    lines = loaded.text.split('\n')
    first, last = loaded.span
    after = [line for line in lines[last:] if not line.startswith('# layout:')]
    while after and not after[-1].strip():
        after.pop()
    places = ' '.join(f'{name}={int(x)},{int(y)}' for name, (x, y) in layout.items()
                      if name == 'heard' or any(spec.name == name for spec in specs))
    text = '\n'.join(lines[:first - 1] + write_wiring(specs, result) + after)
    return text.rstrip('\n') + (f'\n\n# layout: {places}\n' if places else '\n')


class Home:
    """The folder of the user's post-processors, and the folder of examples that cannot be changed."""

    def __init__(self, root, examples=EXAMPLES):
        self.root, self.examples = Path(root).resolve(), Path(examples).resolve()  # One spelling for each file.
        self._nodes, self._graphs, self._loading = {}, {}, []
        self.assets_used = {}  # Graph file -> {name: path} of the assets it read.

    def ensure(self):
        """Make the home. A new one starts with a copy of the first example and a shared prompt."""
        if self.root.exists():
            return
        self.root.mkdir(parents=True)
        starter = self.examples / 'cleanup'
        if starter.is_dir():
            shutil.copytree(starter, self.root / 'cleanup')
        prompt = self.examples / 'system-prompt.md'
        if prompt.is_file():
            shutil.copy(prompt, self.root / 'system-prompt.md')

    def base(self, path):
        """The home or the examples folder, whichever the path is in."""
        path = Path(path).resolve()
        for base in (self.root.resolve(), self.examples.resolve()):
            if path == base or base in path.parents:
                return base
        raise ValueError(f'{path} is not in the post-processor folders')

    def read_only(self, path):
        return self.base(path) == self.examples.resolve()

    def shown(self, path):
        """The path as the user knows it."""
        path = Path(path).resolve()
        base = self.base(path)
        top = 'examples' if base == self.examples.resolve() else 'post'
        return '/'.join([top, *path.relative_to(base).parts])

    # What a file is.

    def graph_file(self, entry):
        """The graph file of a folder or file that is a post-processor, else None."""
        entry = Path(entry)
        if entry.is_dir():
            return entry / GRAPH_FILE if (entry / GRAPH_FILE).is_file() else None
        if entry.suffix == '.py' and entry.is_file():
            try:
                return entry if entry.name == GRAPH_FILE or is_graph_text(entry.read_text('utf-8')) else None
            except (OSError, ValueError):
                return None
        return None

    def name_of(self, graph_path):
        entry = graph_path.parent if graph_path.name == GRAPH_FILE else graph_path
        return unused_name(entry.stem, ())

    def post_processors(self, base=None):
        """Every graph file below the home, outermost first."""
        base = base or self.root
        found = []
        for entry in sorted(base.rglob('*')) if base.is_dir() else ():
            if '.trash' in entry.parts or entry.name.startswith('.'):
                continue
            if entry.is_file() and entry.suffix == '.py' and self.graph_file(entry):
                found.append(entry)
        return found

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
            problems.append(Problem(path, _line_in(error, path), f'{type(error).__name__}: {error}'))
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
        folder, base = path.parent.resolve(), self.base(path)

        def asset(name):
            for place in [folder, *folder.parents]:
                if (place / name).is_file():
                    self.assets_used.setdefault(path, {})[name] = place / name
                    return (place / name).read_text(encoding='utf-8')
                if place == base:
                    break
            raise FileNotFoundError(f'No file named {name} beside {path.name} or in a folder above it')
        asset.__doc__ = prelude.asset.__doc__
        return asset

    def scope(self, folder, skip=None):
        """Every name a file in `folder` starts with, and the problems found while reading them."""
        folder = Path(folder).resolve()
        base = self.base(folder)
        chain = [base, *(base.joinpath(*folder.relative_to(base).parts[:i + 1])
                         for i in range(len(folder.relative_to(base).parts)))]
        names, problems = {name: getattr(prelude, name) for name in prelude.__all__}, []
        for place in chain:
            for entry in sorted(place.iterdir()):
                if entry.name.startswith('.') or entry.name == GRAPH_FILE:
                    continue
                graph_path = self.graph_file(entry)
                if graph_path is not None:
                    if skip is None or graph_path.resolve() != Path(skip).resolve():
                        names[self.name_of(graph_path)] = Inside(self, graph_path, self.name_of(graph_path))
                elif entry.suffix == '.py' and entry.is_file():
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
            loaded.problems.append(Problem(path, None, 'A graph ends with the tuple of its nodes: ( heard | paste, )'))
            return loaded
        last = tree.body[-1]
        loaded.span = (last.lineno, last.end_lineno)
        is_tuple = isinstance(last.value, ast.Tuple)
        tree.body[-1] = ast.copy_location(
            ast.Assign([ast.Name('__wiring__', ast.Store())], last.value), last)
        _make_functions_nodes(tree)
        ast.fix_missing_locations(tree)
        if path.resolve() in self._loading:
            loaded.problems.append(Problem(path, None, f'{self.name_of(path)} is placed inside itself'))
            return loaded
        board = Board()
        names, found = self.scope(path.parent, skip=path)
        loaded.problems.extend(found)
        names.update(self._prelude(path), heard=board.heard, unwired=board.unwired)
        in_scope = set(names)
        self._loading.append(path.resolve())
        self.assets_used.pop(path, None)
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
        loaded.cannot_rewrite = self._why_not_rewritable(loaded, board, is_tuple)
        return loaded

    def _why_not_rewritable(self, loaded, board, is_tuple):
        if self.read_only(loaded.path):
            return 'An example cannot be changed. Duplicate it to make it yours.'
        if not is_tuple:
            return 'The file does not end with a tuple of nodes. Change its edges in the source.'
        first, last = loaded.span
        seen = set()
        for placed in board.placed:
            where = placed.where
            if (where is None or where.file != str(loaded.path) or not first <= where.line <= last
                    or not placed.text or where in seen):
                return 'These edges are made by code the canvas cannot rewrite. Change them in the source.'
            seen.add(where)
        return ''

    # Which one dictation uses.

    @property
    def in_use(self):
        """The graph file dictation is set to use, or None."""
        try:
            chosen = (self.root / 'in-use').read_text(encoding='utf-8').strip()
        except OSError:
            return None
        return self.graph_file(self.root / chosen) if chosen else None

    def use(self, graph_path):
        entry = graph_path.parent if graph_path and graph_path.name == GRAPH_FILE else graph_path
        chosen = entry.resolve().relative_to(self.root.resolve()).as_posix() if entry else ''
        (self.root / 'in-use').write_text(chosen + '\n', encoding='utf-8')

    # Changing files.

    def trash(self, path):
        """Move a file or folder out of the way, into .trash of the home."""
        path = Path(path)
        if self.read_only(path):
            raise PermissionError('An example cannot be deleted')
        bin_ = self.root / '.trash'
        bin_.mkdir(exist_ok=True)
        shutil.move(str(path), str(bin_ / f'{time.strftime("%Y%m%d-%H%M%S")}-{path.name}'))
        self.forget()

    def move(self, path, folder):
        path, folder = Path(path), Path(folder)
        if self.read_only(path) or self.read_only(folder):
            raise PermissionError('Examples cannot be changed')
        target = folder / path.name
        if target.exists():
            raise FileExistsError(f'{folder.name} already has {path.name}')
        if folder.resolve() == path.resolve() or path.resolve() in folder.resolve().parents:
            raise ValueError('A folder cannot be moved into itself')
        shutil.move(str(path), str(target))
        self.forget()
        return target

    def duplicate(self, entry, folder=None):
        """Copy a file or folder, by default from the examples into the home."""
        entry, folder = Path(entry), Path(folder or self.root)
        taken = {path.stem for path in folder.iterdir()}
        target = folder / (unused_name(entry.stem, taken) + entry.suffix)
        (shutil.copytree if entry.is_dir() else shutil.copy)(entry, target)
        self.forget()
        return target

    # One file from many.

    def compile(self, path):
        """The post-processor as one Python file: the files of its nodes one after the other, every
        graph as a function, and the assets it reads as text."""
        loaded = self.load(Path(path))
        if loaded.graph is None or loaded.problems:
            raise ValueError(str(loaded.problems[0]) if loaded.problems else 'no graph')
        parts, assets, done = [], {}, set()
        self._compile_into(loaded, parts, assets, done)
        out = ['#!/usr/bin/env python3',
               f'"""{loaded.graph.name}, compiled by GRUVE from {self.shown(path)}.',
               '',
               'One file: every node it uses, and each graph as one tuple. Text comes in on standard input.',
               '"""',
               'from gruve.shape.post.prelude import *', '']
        if assets:
            out += ['ASSETS = {'] + [f'    {name!r}: {text!r},' for name, text in assets.items()] + ['}',
                    'asset = ASSETS.__getitem__', '']
        out += parts
        out += ['', "if __name__ == '__main__':", f'    raise SystemExit(main({loaded.graph.name}))', '']
        return '\n'.join(out)

    def _compile_into(self, loaded, parts, assets, done):
        if loaded.path.resolve() in done:
            return
        done.add(loaded.path.resolve())
        for placed in loaded.graph.placed:
            node, origin = placed.node, placed.node.origin
            if isinstance(node, Inside):
                inner = self.load(node.path)
                if inner.graph is None or inner.problems:
                    raise ValueError(str(inner.problems[0]) if inner.problems else f'{node.name}: no graph')
                self._compile_into(inner, parts, assets, done)
            elif origin and Path(origin[0]).resolve() not in done and Path(origin[0]) != loaded.path:
                file = Path(origin[0]).resolve()
                if file == Path(prelude.__file__).resolve():
                    continue
                done.add(file)
                self.nodes_in(file)
                parts += [f'# {self.shown(file)}', _with_node_marks(file.read_text(encoding='utf-8')).strip('\n'), '', '']
                for name, where in self.assets_used.get(Path(origin[0]), {}).items():
                    assets[name] = where.read_text(encoding='utf-8')
        for name, where in self.assets_used.get(loaded.path, {}).items():
            assets[name] = where.read_text(encoding='utf-8')
        lines = loaded.text.split('\n')
        first, last = loaded.span
        tree = ast.parse(loaded.text)
        head = lines[:first - 1]
        doc = ast.get_docstring(tree)
        if doc and _is_docstring(tree.body[0]):
            head = head[tree.body[0].end_lineno:]
        head_text = _with_node_marks('\n'.join(head)).strip('\n')
        parts += [f'# {self.shown(loaded.path)}'] + ([head_text, '', ''] if head_text else [])
        parts += ['@graph', f'def {loaded.graph.name}(heard):']
        if doc:
            parts.append('    """' + doc.replace('\n', '\n    ').replace('    \n', '\n') + '"""')
        wiring = lines[first - 1:last]
        parts += ['    return ' + wiring[0]] + ['    ' + line for line in wiring[1:]] + ['', '']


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


def _with_node_marks(text):
    """The source with @node written above each public top-level function that has no decorator."""
    try:
        tree = ast.parse(text)
    except SyntaxError:
        return text
    lines = text.split('\n')
    for statement in reversed(tree.body):
        if (isinstance(statement, ast.FunctionDef) and not statement.name.startswith('_')
                and not statement.decorator_list):
            lines.insert(statement.lineno - 1, '@node')
    return '\n'.join(lines)


def _line_in(error, path):
    if isinstance(error, SyntaxError):
        return error.lineno
    line = None
    for frame in traceback.extract_tb(error.__traceback__):
        if frame.filename == str(path):
            line = frame.lineno
    return line


__all__ = ['GATES', 'Home', 'Loaded', 'Problem', 'Spec', 'in_order', 'rewrite', 'would_loop', 'write_wiring']
