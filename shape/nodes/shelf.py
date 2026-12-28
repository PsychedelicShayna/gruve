"""Your folder of post-processors as it is on disk, and which nodes are in which file.

There is no list of nodes anywhere else. A folder is a folder, a file is a file, and the nodes of a
file are the functions in it that say @node. Moving a file changes the lines that import it.
"""
from __future__ import annotations

import ast
from collections.abc import Iterator
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import time

from .loading import ENDINGS, CannotLoad, to_module, to_python
from .tuples import Drawing, Face, find_functions, read_drawing, read_face

LIBRARY = Path(__file__).resolve().parent
OWN = '.gruve'  # Positions on the canvas and what was deleted. Nothing in it changes what a node does.
# Files of the library that are worth reading, in the order in which someone needs them.
PUBLIC = 'models.py', 'rules.py', 'words.py', 'acts.py', 'envelope.py', 'running.py'
BLANK = '''from gruve import *


@node
def {name}(said):
    """{doc}"""
    return (
        said,
    )[-1]
'''
BLANK_CODE = '''from gruve import *


@node
def {name}(said: str):
    """{doc}"""
    return said
'''
COCONUT = '''from gruve import *


@node
def {name}(said):
    """{doc}"""
    return said |> str.strip
'''
HY = '''(import gruve *)


(defn [node] {name} [said]
  "{doc}"
  (.strip said))
'''


class CannotDo(ValueError):
    """Why a file cannot be moved, made or deleted, in words for the person who asked."""


@dataclass(frozen=True)
class Known:
    """A node, a class or a function that code can use, and where it is written."""
    face: Face
    path: Path
    module: str
    kind: str = 'node'  # node, class or function

    @property
    def is_library(self):
        return self.path.is_relative_to(LIBRARY)


def read_class(item: ast.ClassDef) -> Face:
    from .tuples import Setting
    fields = tuple(
        Setting(field.target.id, ast.unparse(field.value), ast.unparse(field.annotation))
        for field in item.body
        if isinstance(field, ast.AnnAssign) and field.value and isinstance(field.target, ast.Name)
    )
    return Face(item.name, settings=fields, doc=ast.get_docstring(item) or '', row=item.lineno, end_row=item.end_lineno)


def read_plain(item: ast.FunctionDef) -> Face:
    from .tuples import Setting
    words = item.args.posonlyargs + item.args.args
    defaults = [None] * (len(words) - len(item.args.defaults)) + item.args.defaults
    return Face(item.name, tuple(word.arg for word, default in zip(words, defaults) if default is None),
                item.args.vararg.arg if item.args.vararg else item.args.kwarg.arg if item.args.kwarg else '',
                tuple(Setting(word.arg, ast.unparse(default)) for word, default in zip(words, defaults) if default),
                doc=ast.get_docstring(item) or '', row=item.lineno, end_row=item.end_lineno)


class Shelf:
    def __init__(self, home: Path):
        self.home = Path(os.path.abspath(home))
        self.cache = {}
        self.drafts = {}  # Text that is open and not saved yet, by path. It counts as what the file says.
        names = ast.parse((LIBRARY / '__init__.py').read_text())
        self.offered = next([item.value for item in line.value.elts] for line in names.body
                            if isinstance(line, ast.Assign) and line.targets[0].id == '__all__')
        self.library = {}
        for file in PUBLIC:
            for item in ast.parse((LIBRARY / file).read_text()).body:
                if getattr(item, 'name', '') in self.offered:
                    face = read_face(item) if isinstance(item, ast.FunctionDef) else None
                    kind = 'node' if face else 'class' if isinstance(item, ast.ClassDef) else 'function'
                    face = face or (read_class(item) if kind == 'class' else read_plain(item))
                    self.library[item.name] = Known(face, LIBRARY / file, 'gruve', kind)

    # Reading --------------------------------------------------------------------------------

    def text(self, path: Path) -> str:
        if path in self.drafts:
            return self.drafts[path]
        return path.read_bytes().decode('utf-8')

    def python(self, path: Path) -> str:
        """The text of a file as Python, which for Coconut and Hy is what they were turned into."""
        if path.suffix == '.py':
            return self.text(path)
        return to_python(path, self.home, self.drafts.get(path)).read_text(encoding='utf-8')

    def faces(self, path: Path) -> dict[str, Face]:
        """The nodes in a file. What cannot be read has none."""
        try:
            mark = self.drafts[path] if path in self.drafts else path.stat().st_mtime_ns
            if self.cache.get(path, (None,))[0] != mark:
                found = find_functions(ast.parse(self.python(path)))
                self.cache[path] = mark, {name: face for name, item in found.items() if (face := read_face(item))}
            return self.cache[path][1]
        except (OSError, SyntaxError, UnicodeError, CannotLoad):
            self.cache.pop(path, None)
            return {}

    def files(self, folder: Path | None = None) -> Iterator[Path]:
        for place in sorted((folder or self.home).iterdir(), key=lambda place: (place.is_file(), place.name.lower())):
            if place.name.startswith(('.', '__')):
                continue
            if place.is_dir():
                yield from self.files(place)
            else:
                yield place

    def imports(self, source: str) -> dict[str, Known]:
        """What the import lines of a text bring in."""
        try:
            tree = ast.parse(source)
        except SyntaxError:
            return {}
        found = {}
        for line in tree.body:
            if not isinstance(line, ast.ImportFrom) or line.level:
                continue
            module = line.module or ''
            path = self.find_file(module)
            for item in line.names:
                if item.name == '*':
                    found |= self.library if module == 'gruve' else self._known(path) if path else {}
                elif module == 'gruve' and item.name in self.library:
                    found[item.asname or item.name] = self.library[item.name]
                elif path and item.name in (faces := self._known(path)):
                    found[item.asname or item.name] = faces[item.name]
        return found

    def _known(self, path: Path) -> dict[str, Known]:
        module = to_module(path, self.home, LIBRARY)
        return {name: Known(face, path, module) for name, face in self.faces(path).items()}

    def find_file(self, module: str) -> Path | None:
        first, *rest = module.split('.')
        root = {'mine': self.home, 'gruve': LIBRARY}.get(first)
        if not root or not rest:
            return None
        place = root.joinpath(*rest)
        return next((path for ending in ENDINGS if (path := place.with_name(place.name + ending)).is_file()), None)

    def names(self, path: Path) -> dict[str, Known]:
        """Everything that code in this file can call."""
        try:
            source = self.python(path)
        except (OSError, CannotLoad, UnicodeError):
            return dict(self.library)
        return {**self.imports(source), **self._known(path)}

    def draw(self, path: Path, name: str) -> Drawing | None:
        known = self.names(path)
        return read_drawing(self.python(path), name, lambda wanted: self.true_face(known.get(wanted)))

    def true_face(self, known: Known | None, depth=0) -> Face | None:
        """A face with the outputs it really has. What a drawn node gives depends on what is inside it."""
        if not known:
            return None
        face = known.face
        if not face.is_drawn or face.outputs != ('',) or depth > 12:
            return face
        inner = self.names(known.path)
        drawing = read_drawing(
            self.python(known.path), face.name, lambda wanted: self.true_face(inner.get(wanted), depth + 1)
        )
        if drawing and not drawing.results:
            from dataclasses import replace
            return replace(face, outputs=())
        return face

    def all_nodes(self) -> list[Known]:
        """Every node there is: yours first, then those of the library, in its own order."""
        mine = [known for path in self.files() if path.suffix in ENDINGS for known in self._known(path).values()]
        return mine + [self.library[name] for name in self.offered
                       if name in self.library and self.library[name].kind == 'node']

    def uses(self, path: Path, seen=None) -> set[Path]:
        """The files that this one needs, and those that they need."""
        seen = set() if seen is None else seen
        for known in self.imports(self.python(path)).values():
            if known.path not in seen and not known.path.name in PUBLIC:
                seen.add(known.path)
                self.uses(known.path, seen)
        return seen

    def users(self, path: Path) -> list[Path]:
        """Your files that import this one, or name it in Text('...')."""
        place = path.relative_to(self.home)
        module = to_module(path, self.home)
        found = []
        for file in self.files():
            if file != path and file.suffix in ENDINGS:
                text = self.text(file)
                if re.search(rf'\b{re.escape(module)}\b', text) or f"'{place}'" in text or f'"{place}"' in text:
                    found.append(file)
        return found

    def need(self, source: str, path: Path, known: Known) -> tuple[str, str]:
        """The source with a line that imports a node, if it needs one, and the name to call it by."""
        name = known.face.name
        if known.path == path:
            return source, name
        have = self.imports(source)
        for alias, other in have.items():
            if other.path == known.path and other.face.name == name:
                return source, alias
        if known.path.is_relative_to(self.home) and (path in self.uses(known.path)):
            raise CannotDo(f'{known.path.name} already uses {path.name}, so it cannot be used here')
        taken = set(have) | set(find_functions(ast.parse(source)))
        alias, number = name, 1
        while alias in taken:
            number += 1
            alias = f'{name}_{number}'
        line = f'from {known.module} import {name}' + (f' as {alias}' if alias != name else '')
        rows = source.split('\n')
        tree = ast.parse(source)
        last = max((item.end_lineno for item in tree.body if isinstance(item, (ast.Import, ast.ImportFrom))), default=0)
        if (
            not last
            and tree.body
            and isinstance(tree.body[0], ast.Expr)
            and isinstance(tree.body[0].value, ast.Constant)
        ):
            last = tree.body[0].end_lineno
        return '\n'.join([*rows[:last], line, *rows[last:]]), alias

    # Changing -------------------------------------------------------------------------------

    def inside(self, path: Path) -> Path:
        path = Path(os.path.abspath(path))
        if not path.is_relative_to(self.home) or path == self.home:
            raise CannotDo('That is outside of your folder')
        return path

    def write(self, path: Path, text: str):
        path = self.inside(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        half = path.with_name(f'.{path.name}.new')
        half.write_bytes(text.encode('utf-8'))
        if path.exists():
            shutil.copymode(path, half)
        half.replace(path)
        self.drafts.pop(path, None)

    def make(self, path: Path, doc='What this does with your words.', *, is_code=False) -> Path:
        path = self.inside(path)
        if path.exists():
            raise CannotDo(f'{path.name} is already there')
        name = re.sub(r'\W+', '_', path.stem).strip('_').lower() or 'mine'
        blank = {'.py': BLANK_CODE if is_code else BLANK, '.coco': COCONUT, '.hy': HY}.get(path.suffix)
        if blank and not name.isidentifier():
            raise CannotDo('Begin the name with a letter')
        if blank:
            path = path.with_name(f'{name}{path.suffix}')
        self.write(path, blank.format(name=name, doc=doc) if blank else '')
        return path

    def move(self, old: Path, new: Path) -> list[Path]:
        """Move or rename a file or a folder, and correct every line that names it. Returns the files it changed."""
        old, new = self.inside(old), self.inside(new)
        if new.exists():
            raise CannotDo(f'{new.name} is already there')
        if new.is_relative_to(old):
            raise CannotDo('A folder cannot go into itself')
        if (
            new.suffix in ENDINGS
            and not new.stem.isidentifier()
            or new.suffix not in ENDINGS
            and old.is_dir()
            and not new.name.isidentifier()
        ):
            raise CannotDo(f'`{new.stem}` cannot be imported. Use letters, digits and _')
        before, after = old.relative_to(self.home), new.relative_to(self.home)
        changes = [(re.compile(rf"""(['"]){re.escape(str(before))}(?=['"/])"""), rf'\g<1>{after}')]
        if old.is_dir() or old.suffix in ENDINGS:
            names = ('.'.join(['mine', *place.with_suffix('').parts]) for place in (before, after))
            start, end = names
            changes.append((re.compile(rf'\b{re.escape(start)}(?=[\s.]|$)', re.M), end))
        changed = []
        new.parent.mkdir(parents=True, exist_ok=True)
        old.rename(new)
        for file in list(self.files()):
            if file.suffix not in ENDINGS:
                continue
            text = made = file.read_bytes().decode('utf-8')
            for pattern, put in changes:
                made = pattern.sub(put, made)
            if made != text:
                self.write(file, made)
                changed.append(file)
        self.cache.clear()
        self._move_positions(str(before), str(after))
        return changed

    def delete(self, path: Path) -> Path:
        """Move it to a trash inside your folder, from where `restore` brings it back."""
        path = self.inside(path)
        place = self.home / OWN / 'trash' / time.strftime('%Y-%m-%d %H.%M.%S') / path.relative_to(self.home)
        place.parent.mkdir(parents=True, exist_ok=True)
        path.rename(place)
        self.drafts.pop(path, None)
        return place

    def restore(self, trashed: Path) -> Path:
        path = self.home.joinpath(*trashed.relative_to(self.home / OWN / 'trash').parts[1:])
        if path.exists():
            raise CannotDo(f'{path.name} is already there again')
        path.parent.mkdir(parents=True, exist_ok=True)
        trashed.rename(path)
        return path

    # What is not code -------------------------------------------------------------------------

    def recall(self, name: str) -> dict:
        try:
            return json.loads((self.home / OWN / f'{name}.json').read_text())
        except (OSError, ValueError):
            return {}

    def remember(self, name: str, content: dict):
        path = self.home / OWN / f'{name}.json'
        path.parent.mkdir(parents=True, exist_ok=True)
        half = path.with_suffix('.new')
        half.write_text(json.dumps(content, indent=1, ensure_ascii=False, sort_keys=True))
        half.replace(path)

    def _move_positions(self, before: str, after: str):
        for name in 'positions', 'pretend':
            known = self.recall(name)
            moved = {
                (
                    after + key.removeprefix(before)
                    if key == before or key.startswith((f'{before}:', f'{before}/'))
                    else key
                ): value
                for key, value in known.items()
            }
            if moved != known:
                self.remember(name, moved)
