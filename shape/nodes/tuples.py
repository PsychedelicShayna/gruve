"""Reads a node whose whole body is one tuple, which is the kind that can be drawn, and writes it back.

    @node
    def tidy(said):
        return (
            quick := trim(said),
            draft := ask(said, model=Model('claude-haiku-5-5')),
            paste(first(quick, draft)),
        )[-1]

Each element is a part of the drawing, each name is a wire, and the last element is what comes out.
Nothing here runs the code. Every change is a function from one text to another, so the text is the
only thing there is to save, to undo and to run.
"""
from __future__ import annotations

import ast
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field, replace
import keyword
import re
from typing import NamedTuple

RULES = 'first', 'prefer', 'every', 'queue', 'each'  # What an input does when more than one thing arrives.
WIDTH = 100
STEP = '    '


class CannotDraw(ValueError):
    """Why something cannot be drawn or changed, in words for the person at the canvas."""


class End(NamedTuple):
    """Where a wire starts: a part, or an input of the drawing, and which output of it."""
    part: str
    pin: str = ''

    def __str__(self):
        return f'{self.part}.{self.pin}' if self.pin else self.part


@dataclass(frozen=True)
class Socket:
    """One argument: wires with the rule for how they meet, or a value that is written in."""
    name: str
    ends: tuple[End, ...] = ()
    rule: str = ''
    value: str = ''

    @property
    def is_wired(self):
        return bool(self.ends)


@dataclass(frozen=True)
class Part:
    """One element of the tuple: a call of a node."""
    id: str
    calls: str
    sockets: tuple[Socket, ...] = ()
    is_named: bool = False
    text: str = ''    # As it was written. Blank once it has changed and has to be written again.
    note: str = ''    # The comment above it.
    inside: str = ''  # The part it was written inside of, as in paste(trim(said)).
    row: int = 0

    def socket(self, name):
        return next((socket for socket in self.sockets if socket.name == name), None)


@dataclass(frozen=True)
class Setting:
    """A parameter with a default, which therefore needs no wire."""
    name: str
    value: str
    kind: str = ''


@dataclass(frozen=True)
class Face:
    """What a node looks like from outside. All of it is in its `def` line, never in its body."""
    name: str
    inputs: tuple[str, ...] = ()
    many: str = ''  # The name of *wires, if it takes any number of them.
    settings: tuple[Setting, ...] = ()
    outputs: tuple[str, ...] = ('',)  # ('',) is one output, () none, and names are several ways out.
    doc: str = ''
    is_drawn: bool = False
    is_rule: bool = False
    makes: str = ''  # What to call the wire that comes out, unless the person says otherwise.
    row: int = 0
    end_row: int = 0

    @property
    def headline(self):
        return self.doc.strip().partition('\n')[0]


@dataclass(frozen=True)
class Drawing:
    name: str
    inputs: tuple[str, ...]
    settings: tuple[Setting, ...]
    parts: tuple[Part, ...]
    results: tuple[Socket, ...] = ()  # One with a blank name, or one for each output that is named.
    doc: str = ''
    problems: tuple[tuple[int, str], ...] = ()
    calls: dict = field(default_factory=dict, compare=False)  # Where each call is written, to its name.

    def part(self, id):
        return next((part for part in self.parts if part.id == id), None)

    def wires(self):
        """Every wire, as (start, part it goes to, input of that part). A blank part is the way out."""
        for part in self.parts:
            for socket in part.sockets:
                for end in socket.ends:
                    yield end, part.id, socket.name
        for socket in self.results:
            for end in socket.ends:
                yield end, '', socket.name


# Reading ---------------------------------------------------------------------------------------

def find_functions(tree) -> dict[str, ast.FunctionDef]:
    return {item.name: item for item in tree.body if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef))}


def find_decorator(function):
    """The @node or @rule on a function, as its name and its keywords, or None."""
    for decorator in function.decorator_list:
        call = decorator if isinstance(decorator, ast.Call) else None
        target = call.func if call else decorator
        name = target.id if isinstance(target, ast.Name) else target.attr if isinstance(target, ast.Attribute) else ''
        if name in ('node', 'rule'):
            return name, {item.arg: item.value for item in call.keywords} if call else {}
    return None


def find_tuple(function) -> ast.Tuple | None:
    """The tuple that is the whole body of a function, or None if the body is ordinary code."""
    body = function.body
    if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant):
        body = body[1:]
    if len(body) != 1 or not isinstance(body[0], ast.Return) or not isinstance(body[0].value, ast.Subscript):
        return None
    index = body[0].value.slice
    is_last = (
        isinstance(index, ast.UnaryOp) and isinstance(index.op, ast.USub) and getattr(index.operand, 'value', 0) == 1
    )
    return body[0].value.value if is_last and isinstance(body[0].value.value, ast.Tuple) else None


def is_nothing(expression):
    return expression is None or isinstance(expression, ast.Constant) and expression.value is None


def read_face(function, source='') -> Face | None:
    """The face of a function that says it is a node, or None."""
    if not (decorator := find_decorator(function)):
        return None
    kind, options = decorator
    words = function.args.posonlyargs + function.args.args
    defaults = [None] * (len(words) - len(function.args.defaults)) + function.args.defaults
    pairs = [*zip(words, defaults), *zip(function.args.kwonlyargs, function.args.kw_defaults)]
    makes = getattr(options.get('makes'), 'value', '')
    names = options.get('out')
    names = tuple(item.value for item in names.elts) if isinstance(names, (ast.Tuple, ast.List)) else ()
    gives_nothing = isinstance(function.returns, ast.Constant) and function.returns.value is None
    drawn = find_tuple(function) if kind == 'node' else None
    if drawn and drawn.elts and not names:
        last = drawn.elts[-1]
        if isinstance(last, ast.Call) and getattr(last.func, 'id', '') == 'Out':
            names = tuple(item.arg for item in last.keywords if item.arg)
        gives_nothing = gives_nothing or is_nothing(last)
    rows = [item.lineno for item in function.decorator_list]
    return Face(
        function.name, tuple(word.arg for word, default in pairs if default is None),
        function.args.vararg.arg if function.args.vararg else '',
        tuple(Setting(word.arg, ast.unparse(default), ast.unparse(word.annotation) if word.annotation else '')
              for word, default in pairs if default is not None),
        names or (() if gives_nothing else ('',)), ast.get_docstring(function) or '',
        drawn is not None, kind == 'rule', makes, min([function.lineno, *rows]), function.end_lineno)


class Reader:
    """Reads one tuple. `find_face` gives the face of whatever a name stands for, or None."""

    def __init__(self, source, function, drawn, find_face):
        self.source, self.function, self.drawn, self.find_face = source, function, drawn, find_face
        self.face = read_face(function)
        self.known = set(self.face.inputs)
        self.parts, self.problems, self.calls = [], [], {}
        # Names that are written win over names that are made up, wherever they stand.
        self.taken = self.known | {item.name for item in self.face.settings} | {
            item.target.id for item in ast.walk(drawn) if isinstance(item, ast.NamedExpr)}

    def _name_part(self, calls):
        name, number = calls, 1
        while name in self.taken:
            number += 1
            name = f'{calls}_{number}'
        self.taken.add(name)
        return name

    def _text(self, item):
        return ast.get_source_segment(self.source, item) or ast.unparse(item)

    def _has_wire(self, item):
        return any(isinstance(inner, ast.Name) and inner.id in self.known for inner in ast.walk(item)) or any(
            isinstance(inner, ast.NamedExpr) for inner in ast.walk(item))

    def _remember(self, item, name):
        self.calls[item.lineno, item.col_offset, item.end_lineno, item.end_col_offset] = name

    def _read_end(self, item, inside):
        """Where one wire starts. A call that is written in place becomes a part of its own."""
        if isinstance(item, ast.Name) and item.id in self.known:
            return End(item.id)
        if isinstance(item, ast.Attribute) and isinstance(item.value, ast.Name) and item.value.id in self.known:
            return End(item.value.id, item.attr)
        if isinstance(item, (ast.Call, ast.NamedExpr, ast.BinOp)):
            return End(self._read_part(item, inside).id)
        if isinstance(item, ast.Attribute):
            return End(self._read_end(item.value, inside).part, item.attr)
        raise CannotDraw(f'`{self._text(item)}` is more than a wire. Put it in a node of its own')

    def _read_socket(self, name, item, owner):
        if isinstance(item, ast.Call) and getattr(item.func, 'id', '') in RULES and not item.keywords:
            self._remember(item, f'{owner}.{name}')
            return Socket(name, tuple(self._read_end(end, owner) for end in item.args), item.func.id)
        if self._has_wire(item):
            return Socket(name, (self._read_end(item, owner),))
        return Socket(name, value=self._text(item))

    def _read_part(self, item, inside='', note=''):
        whole = item
        name = ''
        if isinstance(item, ast.NamedExpr):
            name, item = item.target.id, item.value
        piped = None
        if isinstance(item, ast.BinOp) and isinstance(item.op, ast.BitOr):  # said | trim is trim(said)
            piped, place, item = item.left, item, item.right
            call = item if isinstance(item, ast.Call) else ast.Call(item, [], [])
        else:
            call = place = item
        if not isinstance(call, ast.Call) or not isinstance(call.func, (ast.Name, ast.Attribute)):
            raise CannotDraw(f'`{self._text(whole)}` is not a call of a node')
        calls = ast.unparse(call.func)
        id = name or self._name_part(calls.rpartition('.')[2])
        self._remember(place, id)
        if call is not place and hasattr(call, 'lineno'):
            self._remember(call, id)
        face = self.find_face(calls)
        words = [face.many] * 99 if face and face.many else list(face.inputs) + [
            setting.name for setting in face.settings] if face else []
        given = [piped] * (piped is not None) + call.args
        if any(isinstance(item, ast.Starred) for item in given) or any(not item.arg for item in call.keywords):
            raise CannotDraw(f'`{self._text(whole)}` spreads its arguments with a star')
        sockets = []
        if face and face.many:
            loose = tuple(self._read_end(item, id) for item in given)
            if loose:
                sockets.append(Socket(face.many, loose))
        else:
            if face and len(given) > len(words):
                raise CannotDraw(f'`{calls}` takes {len(words)} inputs, not {len(given)}')
            for index, item in enumerate(given):
                sockets.append(
                    self._read_socket(words[index] if index < len(words) else f'input {index + 1}', item, id)
                )
        for item in call.keywords:
            sockets.append(self._read_socket(item.arg, item.value, id))
        if name:
            self.known.add(name)
        made = Part(id, calls, tuple(sockets), bool(name), self._text(whole), note, inside, whole.lineno)
        self.parts.append(made)  # After those written inside it, which run first.
        return made

    def _find_note(self, item):
        lines, row, note = self.source.split('\n'), item.lineno - 2, []
        while row >= self.drawn.lineno - 1 and lines[row].strip().startswith('#'):
            note.insert(0, lines[row].strip().lstrip('#').strip())
            row -= 1
        return ' '.join(note)

    def read(self) -> Drawing:
        results = ()
        for index, item in enumerate(self.drawn.elts):
            is_last = index == len(self.drawn.elts) - 1
            try:
                if is_last and isinstance(item, (ast.Name, ast.Attribute)):
                    results = Socket('', (self._read_end(item, ''),)),
                elif is_last and isinstance(item, ast.Call) and getattr(item.func, 'id', '') == 'Out':
                    results = tuple(self._read_socket(word.arg, word.value, '') for word in item.keywords)
                elif is_last and isinstance(item, ast.Call) and getattr(item.func, 'id', '') in RULES:
                    results = self._read_socket('', item, ''),
                elif not is_nothing(item):
                    part = self._read_part(item, note=self._find_note(item))
                    face = self.find_face(part.calls)
                    if is_last and (not face or face.outputs == ('',)):
                        results = Socket('', (End(part.id),)),
            except CannotDraw as problem:
                self.problems.append((item.lineno, str(problem)))
        self._check()
        return Drawing(self.function.name, self.face.inputs, self.face.settings, tuple(self.parts), results,
                       self.face.doc, tuple(self.problems), self.calls)

    def _check(self):
        for part in self.parts:
            if not (face := self.find_face(part.calls)):
                self.problems.append((part.row, f'There is no node called `{part.calls}` here'))
                continue
            for socket in part.sockets:
                if socket.name not in (*face.inputs, face.many, *(setting.name for setting in face.settings)):
                    self.problems.append((part.row, f'`{part.calls}` has no `{socket.name}`'))
        outputs = {part.id: face.outputs for part in self.parts if (face := self.find_face(part.calls))}
        for part in self.parts:
            for end in (end for socket in part.sockets for end in socket.ends):
                if end.pin not in outputs.get(end.part, (end.pin,)):
                    has = ', '.join(name for name in outputs[end.part] if name)
                    said = (
                        f'has no output `{end.pin}`' if end.pin else f'has {has}: pick one' if has else 'gives nothing'
                    )
                    self.problems.append((part.row, f'`{end.part}` {said}'))


def read_drawing(source: str, name: str, find_face: Callable[[str], Face | None], tree=None) -> Drawing | None:
    """The drawing of a function, or None if its body is ordinary code."""
    function = find_functions(tree or ast.parse(source)).get(name)
    drawn = find_tuple(function) if function and find_decorator(function) else None
    return Reader(source, function, drawn, find_face).read() if drawn else None


# Writing ---------------------------------------------------------------------------------------

def write_ends(socket: Socket) -> str:
    if not socket.ends:
        return socket.value
    ends = ', '.join(map(str, socket.ends))
    if socket.rule or len(socket.ends) > 1:
        return f'{socket.rule or "queue"}({ends})'
    return ends


def write_call(part: Part, face: Face | None, indent: str) -> str:
    """A part as code. Inputs are written by place as far as possible, and settings by name."""
    words, by_place = [], True
    if face and face.many:
        socket = part.socket(face.many)
        words += map(str, socket.ends if socket else ())
    for name in face.inputs if face else ():
        socket = part.socket(name)
        if not socket or not write_ends(socket):
            by_place = False
        else:
            words.append(write_ends(socket) if by_place else f'{name}={write_ends(socket)}')
    done = {*face.inputs, face.many} if face else set()
    for socket in part.sockets:
        if socket.name not in done and write_ends(socket):
            is_word = socket.name.isidentifier()
            words.append(f'{socket.name}={write_ends(socket)}' if is_word else write_ends(socket))
    start = f'{part.id} := {part.calls}(' if part.is_named else f'{part.calls}('
    line = start + ', '.join(words) + ')'
    if len(indent) + len(line) + 1 <= WIDTH and '\n' not in line:
        return line
    return start + ''.join(f'\n{indent}{STEP}{word},' for word in words) + f'\n{indent})'


def sort_parts(parts: Iterable[Part]) -> list[Part]:
    """Each part after those it needs, and otherwise as they were."""
    left, done, result = list(parts), set(), []
    ids = {part.id for part in left}
    while left:
        ready = next((part for part in left if all(
            end.part in done or end.part not in ids for socket in part.sockets for end in socket.ends)), None)
        if ready is None:
            raise CannotDraw('That would lead back into itself')
        left.remove(ready)
        done.add(ready.id)
        result.append(ready)
    return result


def find_sources(drawing: Drawing, id: str) -> set[str]:
    """The part itself and all it needs. A wire from it to one of these would be a loop."""
    found, left = set(), [id]
    while left:
        if (part := drawing.part(left.pop())) and part.id not in found:
            found.add(part.id)
            left += [end.part for socket in part.sockets for end in socket.ends]
    return found


def find_free_name(wanted: str, taken) -> str:
    wanted = re.sub(r'\W+', '_', wanted.strip().lower()).strip('_') or 'part'
    wanted = f'{wanted}_' if keyword.iskeyword(wanted) or wanted[0].isdigit() else wanted
    name, number = wanted, 1
    if name in taken and (counted := re.fullmatch(r'(.+)_(\d{1,3})', wanted)):
        wanted, number = counted[1], int(counted[2])  # After draft_1 comes draft_2, and not draft_1_2.
    while name in taken:
        number += 1
        name = f'{wanted}_{number}'
    return name


def find_taken(drawing: Drawing) -> set[str]:
    return {part.id for part in drawing.parts} | set(drawing.inputs) | {item.name for item in drawing.settings} | {
        part.calls for part in drawing.parts}


def name_wire(drawing: Drawing, calls: str, face: Face | None) -> str:
    """A name for what a part gives, such as `notes` after `tidy_notes`, and `after_shout` after `shout`.

    It may never be the name of a node, or Python could no longer find that node.
    """
    plain = calls.rpartition('.')[2]
    first, _, rest = plain.partition('_')
    wanted = face.makes if face and face.makes else rest or f'after_{first}'
    return find_free_name(wanted, find_taken(drawing) | {calls, plain, *RULES})


def free_name(drawing: Drawing, name: str, *ends: End | None) -> tuple:
    """A node with this name is about to be called here, so no wire may have it. Returns the drawing and the ends."""
    part = drawing.part(name)
    if not part or not part.is_named:
        return drawing, *ends
    new = find_free_name(f'{name}_1', find_taken(drawing) | {*RULES})
    return rename_part(drawing, name, new), *(end._replace(part=new) if end and end.part == name else end
                                              for end in ends)


def follow_name(sockets, id: str, name: str):
    return tuple(replace(socket, ends=tuple(
        End(name, end.pin) if end.part == id else end for end in socket.ends)) for socket in sockets)


def rename_part(drawing: Drawing, id: str, name: str) -> Drawing:
    """Give the wire that comes out of a part another name, everywhere it is used."""
    if name == id:
        return drawing
    if not name.isidentifier() or keyword.iskeyword(name):
        raise CannotDraw(f'`{name}` cannot be a name in Python')
    if name in find_taken(drawing) or name in RULES:
        raise CannotDraw(f'`{name}` is taken')
    parts = []
    for part in drawing.parts:
        sockets = follow_name(part.sockets, id, name)
        inside = name if part.inside == id else part.inside
        if part.id == id:
            part = replace(part, id=name, is_named=True, text='')
        elif sockets != part.sockets:
            part = replace(part, sockets=sockets, text='')
        parts.append(replace(part, inside=inside))
    return replace(drawing, parts=tuple(parts), results=follow_name(drawing.results, id, name))


def loosen(drawing: Drawing) -> Drawing:
    """Parts that were written inside a part that has changed have to be written on their own."""
    parts = {part.id: part for part in drawing.parts}
    for end, to, _ in drawing.wires():  # One that something else listens to as well has to stand alone.
        part = parts.get(end.part)
        if part and part.inside and not part.is_named and to != part.inside:
            parts[part.id] = replace(part, text='')
    changed = True
    while changed:
        changed = False
        for part in list(parts.values()):
            outer = parts.get(part.inside)
            if part.inside and (outer is None or not outer.text or not part.text):
                parts[part.id] = replace(part, inside='', text='')
                if outer and outer.text:
                    parts[outer.id] = replace(outer, text='')
                changed = True
    return replace(drawing, parts=tuple(parts.values()))


def write_drawing(source: str, drawing: Drawing, find_face) -> str:
    """The source with this drawing as the body of its function. Whatever did not change stays as written."""
    function = find_functions(ast.parse(source))[drawing.name]
    statement = function.body[-1]
    drawing = loosen(drawing)
    order = sort_parts(drawing.parts)
    last = order[-1].id if order else ''
    used = {end.part for end, to, _ in drawing.wires() if to or end.part != last}
    for part in drawing.parts:  # A wire that several use, or that now stands alone, needs a name.
        if part.id in used and not part.is_named and not part.inside:
            drawing = rename_part(drawing, part.id, name_wire(drawing, part.calls, find_face(part.calls)))
    parts = sort_parts(drawing.parts)
    indent = ' ' * (statement.col_offset + len(STEP))
    lines = []
    for part in parts:
        if part.inside:
            continue
        lines += [f'# {line}' for line in part.note.split('\n') if line]
        lines.append((part.text or write_call(part, find_face(part.calls), indent)) + ',')
    wired = [socket for socket in drawing.results if socket.ends]
    last = parts[-1] if parts else None
    if wired and wired[0].name:
        lines.append(f'Out({", ".join(f"{socket.name}={write_ends(socket)}" for socket in wired)}),')
    elif wired:
        is_already_last = last and wired[0].ends == (End(last.id),) and not wired[0].rule and not last.inside
        if not is_already_last:
            lines.append(write_ends(wired[0]) + ',')
    elif not last or find_face(last.calls) is None or find_face(last.calls).outputs == ('',):
        lines.append('None,')
    body = ''.join(f'{indent}{line}\n' for line in lines)
    text = f'return (\n{body}{" " * statement.col_offset})[-1]'
    return put_text(source, statement, text)


def find_offsets(source: str, item) -> tuple[int, int]:
    """Where an item of the syntax tree is in the text. The tree counts columns in bytes."""
    lines = source.split('\n')

    def offset(row, column):
        return sum(len(line) + 1 for line in lines[:row - 1]) + len(lines[row - 1].encode()[:column].decode())

    return offset(item.lineno, item.col_offset), offset(item.end_lineno, item.end_col_offset)


def put_text(source: str, item, text: str) -> str:
    start, end = find_offsets(source, item)
    return source[:start] + text + source[end:]


# Changing --------------------------------------------------------------------------------------

def change_part(drawing: Drawing, id: str, **changes) -> Drawing:
    return replace(drawing, parts=tuple(
        replace(part, **{'text': '', **changes}) if part.id == id else part for part in drawing.parts))


def set_socket(part: Part, socket: Socket) -> tuple[Socket, ...]:
    """The sockets of a part with one of them replaced, added, or left out because it is empty."""
    names = [item.name for item in part.sockets]
    sockets = [socket if item.name == socket.name else item for item in part.sockets]
    if socket.name not in names:
        sockets.append(socket)
    return tuple(item for item in sockets if item.ends or item.value)


def add_part(drawing: Drawing, face: Face, after: End | None = None) -> tuple[Drawing, str]:
    """A new part, already wired to `after` if that is given. Returns the drawing and the part's id."""
    id = name_wire(drawing, face.name, face) if face.outputs else find_free_name(face.name, {
        part.id for part in drawing.parts})
    target = face.many or (face.inputs[0] if face.inputs else '')
    sockets = (Socket(target, (after,)),) if after and target else ()
    part = Part(id, face.name, sockets, is_named=bool(face.outputs))
    return replace(drawing, parts=(*drawing.parts, part)), id


def connect(drawing: Drawing, start: End, to: str, socket_name: str, face: Face | None = None) -> Drawing:
    """A wire from an output to an input. If the input has a wire already, they meet there under a rule."""
    if to == '':
        socket = next((item for item in drawing.results if item.name == socket_name), Socket(socket_name))
    elif part := drawing.part(to):
        socket = part.socket(socket_name) or Socket(socket_name)
    else:
        raise CannotDraw(f'There is no `{to}` here')
    if start in socket.ends:
        return drawing
    ends = (*socket.ends, start)
    is_open = bool(face and face.many == socket_name)
    socket = Socket(socket_name, ends, socket.rule or ('first' if len(ends) > 1 and not is_open else ''))
    drawing = put_socket(drawing, to, socket)
    sort_parts(drawing.parts)  # Refuses a loop before anything is written.
    return drawing


def put_socket(drawing: Drawing, to: str, socket: Socket) -> Drawing:
    if to:
        return change_part(drawing, to, sockets=set_socket(drawing.part(to), socket))
    others = tuple(item for item in drawing.results if item.name != socket.name)
    return replace(drawing, results=(*others, socket) if socket.ends else others)


def disconnect(drawing: Drawing, start: End, to: str, socket_name: str) -> Drawing:
    sockets = drawing.part(to).sockets if to else drawing.results
    socket = next(item for item in sockets if item.name == socket_name)
    ends = tuple(end for end in socket.ends if end != start)
    return put_socket(drawing, to, replace(socket, ends=ends, rule=socket.rule if len(ends) > 1 else ''))


def set_rule(drawing: Drawing, to: str, socket_name: str, rule: str) -> Drawing:
    sockets = drawing.part(to).sockets if to else drawing.results
    socket = next(item for item in sockets if item.name == socket_name)
    return put_socket(drawing, to, replace(socket, rule=rule))


def reorder_ends(drawing: Drawing, to: str, socket_name: str, ends: tuple[End, ...]) -> Drawing:
    sockets = drawing.part(to).sockets if to else drawing.results
    socket = next(item for item in sockets if item.name == socket_name)
    return put_socket(drawing, to, replace(socket, ends=ends))


def swap_end(drawing: Drawing, old: End, new: End, to: str, socket_name: str) -> Drawing:
    """Let a wire begin somewhere else. It keeps its place in the order, and the rule stays."""
    sockets = drawing.part(to).sockets if to else drawing.results
    socket = next(item for item in sockets if item.name == socket_name)
    ends = tuple(dict.fromkeys(new if end == old else end for end in socket.ends))
    drawing = put_socket(drawing, to, replace(socket, ends=ends, rule=socket.rule if len(ends) > 1 else ''))
    sort_parts(drawing.parts)
    return drawing


def set_value(drawing: Drawing, id: str, name: str, value: str) -> Drawing:
    """Write a value into an input or a setting. A blank one goes back to the default."""
    if value:
        try:
            ast.parse(value.strip(), mode='eval')
        except SyntaxError as error:
            raise CannotDraw(f'`{value}` is not a Python value: {error.msg}') from None
    return change_part(drawing, id, sockets=set_socket(drawing.part(id), Socket(name, value=value.strip())))


def remove_parts(drawing: Drawing, ids: Iterable[str]) -> Drawing:
    """Take parts out. Where a removed part only passed one wire on, that wire is joined up again."""
    ids = set(ids)
    for id in ids:
        part = drawing.part(id)
        inputs = [end for socket in part.sockets for end in socket.ends]
        for end, to, name in list(drawing.wires()):
            if end.part == id and to not in ids:
                drawing = disconnect(drawing, end, to, name)
                if len(inputs) == 1 and not end.pin and inputs[0].part not in ids:
                    drawing = connect(drawing, inputs[0], to, name)
        drawing = replace(drawing, parts=tuple(part for part in drawing.parts if part.id != id))
    return drawing


def all_sockets(drawing: Drawing) -> list[tuple[str, Socket]]:
    """Every input with what it belongs to, and the ways out, which belong to ''."""
    return [(part.id, socket) for part in drawing.parts for socket in part.sockets] + [
        ('', socket) for socket in drawing.results]


def group_parts(source: str, drawing: Drawing, ids: Iterable[str], name: str, find_face, doc='') -> str:
    """Make one node out of several. They move into a new function, which stands above this one."""
    ids = set(ids)
    chosen = [part for part in sort_parts(loosen(drawing).parts) if part.id in ids]
    if not chosen:
        raise CannotDraw('Select the nodes to put together first')
    tree = ast.parse(source)
    if name in find_functions(tree) or not name.isidentifier() or keyword.iskeyword(name) or find_face(name):
        raise CannotDraw(f'`{name}` is taken' if name.isidentifier() else f'`{name}` cannot be a name in Python')
    coming, going = [], []
    for end, to, _ in drawing.wires():
        if to in ids and end.part not in ids and end not in coming:
            coming.append(end)
        if to not in ids and end.part in ids and end not in going:
            going.append(end)
    names = {}
    for end in coming:
        names[end] = find_free_name(end.pin or end.part, {*names.values(), *ids})

    def enter(socket):
        return replace(socket, ends=tuple(End(names[end]) if end in names else end for end in socket.ends))

    inner = tuple(replace(part, sockets=tuple(map(enter, part.sockets)), text='', inside='') for part in chosen)
    used = {word.id for part in inner for socket in part.sockets if socket.value
            for word in ast.walk(ast.parse(socket.value, mode='eval')) if isinstance(word, ast.Name)}
    settings = tuple(item for item in drawing.settings if item.name in used)
    # Nodes that only meet each other, as in a race, take the rule along. Then one way leads out.
    leading = [
        (to, socket) for to, socket in all_sockets(drawing) if to not in ids and going and {*socket.ends} & {*going}
    ]
    meeting = leading[0][1] if len(leading) == 1 else None
    is_met = bool(
        meeting and len(going) > 1 and {*meeting.ends} == {*going} and meeting.rule in ('first', 'prefer', 'every')
    )
    several = len(going) > 1 and not is_met
    results = (Socket('', meeting.ends, meeting.rule),) if is_met else tuple(
        Socket(find_free_name(end.pin or end.part, ()) if several else '', (end,)) for end in going)
    words = [
        *names.values(),
        *(f'{item.name}{f": {item.kind}" if item.kind else ""}={item.value}' for item in settings),
    ]
    head = f'@node\ndef {name}({", ".join(words)}){"" if going else " -> None"}:\n'
    text = f'{head}{STEP}"""{doc or "What these nodes do together."}"""\n{STEP}return (None,)[-1]\n'
    made = Drawing(name, tuple(names.values()), settings, inner, results)
    text = write_drawing(text, made, find_face)
    sockets = tuple(Socket(names[end], (end,)) for end in coming) + tuple(
        Socket(item.name, value=item.name) for item in settings)
    taken = {part.id for part in drawing.parts if part.id not in ids} | set(drawing.inputs) | {name}
    wanted = f'{name}_1' if several or is_met else going[0].part if going else ''
    outer = Part(find_free_name(wanted, taken) if going else name, name, sockets, is_named=bool(going))

    def leave(socket):
        ends = tuple(
            dict.fromkeys(
                End(outer.id, '' if is_met else results[going.index(end)].name) if end in going else end
                for end in socket.ends
            )
        )
        return replace(socket, ends=ends, rule=socket.rule if len(ends) > 1 else '')

    kept = []
    for part in loosen(drawing).parts:
        if part.id not in ids:
            sockets = tuple(map(leave, part.sockets))
            kept.append(part if sockets == part.sockets else replace(part, sockets=sockets, text='', inside=''))
    after = replace(drawing, parts=(*kept, outer), results=tuple(map(leave, drawing.results)))
    face = read_face(find_functions(ast.parse(text))[name])
    source = write_drawing(source, after, lambda wanted: face if wanted == name else find_face(wanted))
    function = find_functions(ast.parse(source))[drawing.name]
    row = min([function.lineno, *(item.lineno for item in function.decorator_list)]) - 1
    lines = source.split('\n')
    return '\n'.join([*lines[:row], *text.rstrip('\n').split('\n'), '', '', *lines[row:]])
