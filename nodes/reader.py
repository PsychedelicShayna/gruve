"""Read a Python file as functions and graphs, without running it.

The runner and the editor both read graphs here, so what is drawn is what runs. A graph is a function
under `@graph` whose body only wires: every line binds a name, calls something or returns. Any
expression that mentions a wire is a node. What cannot be drawn is refused, with its line and why.
"""
import ast
import builtins
from collections import namedtuple
import re
import symtable
import sys

# One parameter. `kind` is 'plain', 'positional', 'rest' for *these, 'named', or 'others' for **these.
Parameter = namedtuple("Parameter", "name kind default annotation")
# A top-level function or class. `kind` is 'function', 'graph', 'effect' or 'class'. Lines count from 1.
# `outputs` names the parts if every return gives a tuple of the same length.
Function = namedtuple("Function", "name kind parameters doc line end_line start end outputs")
# Where a name of the file comes from. `name` is None for `import module`.
Import = namedtuple("Import", "module name line start end")
# What one input of a node gets. `node` and `slot` say from where, or `node` is None for a setting.
# `kind` is 'at' (key: which argument), 'named' (key: its keyword), 'spread', 'spread named',
# 'choice' (key: which operand of an `or` or a list) or 'mention' (key: the name in an expression).
# `spans` are the places in the text: one, or each mention of the same wire. `outer` also has the keyword or star.
Argument = namedtuple("Argument", "kind key node slot text spans outer code")
# One line of a graph. `kind` is 'bind', 'bare' or 'return', and `targets` are the places of its names.
Statement = namedtuple("Statement", "kind names node start end line end_line targets")
# A name that a graph uses, although nothing in its file gives it a meaning. Whatever needs it is going to fail.
Missing = namedtuple("Missing", "name line")

REST = {"rest", "others"}


class Refused(Exception):
    """This text cannot be drawn, or cannot work. `line` counts from 1, and 0 means the file as a whole.

    `file` is where that is, if it can be another file than the one that somebody looks at.
    """

    def __init__(self, line, why, file=None):
        super().__init__(f"line {line}: {why}")
        self.line, self.why, self.file = line, why, file

    def tell(self, path=None):
        """In words, for somebody who looks at the file `path`."""
        line = f"line {self.line}" if self.line else ""
        if self.file and self.file != path:
            return f"{', '.join(filter(None, (self.file, line)))}: {self.why}"
        return f"{line.capitalize()}: {self.why}" if line else self.why


class Lines:
    """Turns Python's places, a line and a byte in it, into places in the text."""

    def __init__(self, text):
        self.text = text
        self.starts = [0, *(match.end() for match in re.finditer(r"\r\n|\r|\n", text))]

    def at(self, line, byte):
        start = self.starts[line - 1]
        row = self.text[start:self.starts[line]] if line < len(self.starts) else self.text[start:]
        return start + (byte if row.isascii() else len(row.encode()[:byte].decode()))

    def span(self, node):
        return self.at(node.lineno, node.col_offset), self.at(node.end_lineno, node.end_col_offset)

    def find_line(self, place):
        """The line, from 1, that a place in the text is on."""
        low, high = 0, len(self.starts)
        while high - low > 1:
            middle = (low + high) // 2
            low, high = (middle, high) if self.starts[middle] <= place else (low, middle)
        return low + 1

    def cut(self, node):
        start, end = self.span(node)
        return self.text[start:end]


class Node:
    """One box: a use of a function, or an expression that mentions a wire.

    `kind` is 'input', 'call', 'or', 'list', 'expression' or 'return'. `names` are the wires that it
    makes. With `unpacks`, each name takes one part of what it gives.
    """

    def __init__(self, id, kind, title, arguments=(), *, names=(), unpacks=False, span=(0, 0), line=0, code=None,
                 statement=None):
        self.id, self.kind, self.title, self.arguments = id, kind, title, tuple(arguments)
        self.names, self.unpacks, self.span, self.line = tuple(names), unpacks, span, line
        self.code, self.statement = code, statement

    def __repr__(self):
        return f"<{self.kind} {self.id}: {self.title}>"


class Graph:
    """The body of one graph: its nodes in the order in which Python would reach them."""

    def __init__(self, function, nodes, statements, parts, missing=()):
        self.function, self.nodes, self.statements = function, nodes, statements
        self.parts = parts  # The places of everything in the body, also of a docstring and `pass`.
        self.missing = tuple(missing)
        self.users = {}  # (node, slot) to every (node, index of its argument) that takes from there.
        for node in nodes.values():
            for index, argument in enumerate(node.arguments):
                if argument.node is not None:
                    self.users.setdefault((argument.node, argument.slot), []).append((node.id, index))

    @property
    def name(self):
        return self.function.name

    def find_users(self, id):
        """Every (node, index) that takes something from this node."""
        return [user for (node, _), users in self.users.items() if node == id for user in users]

    @property
    def sinks(self):
        """Where the pulling starts: the return, and what is made but never taken."""
        return [node.id for node in self.nodes.values()
                if node.kind == "return" or node.kind != "input" and not self.find_users(node.id)]

    def find_wire(self, id, slot):
        """How the text calls one output of a node, or '' if it has no name."""
        names = self.nodes[id].names
        return names[slot or 0] if names else ""


class Module:
    """What one file defines and imports."""

    def __init__(self, text, lines, tree):
        self.text, self.lines, self.tree = text, lines, tree
        self.functions, self.graphs, self.imports = {}, {}, {}
        self.has_library = False  # `from gruve.nodes import *`
        self.last_import = None   # The span of the last import, to write another one after it.
        self.constants = set()
        self.names = None  # Everything that it gives a meaning to, or None if we cannot tell.


# Names -------------------------------------------------------------------------------------


def find_free_names(node, bound=frozenset()):
    """Each name that an expression takes from outside of itself."""
    if isinstance(node, ast.Name):
        if node.id not in bound:
            yield node
    elif isinstance(node, ast.Lambda):
        for default in (*node.args.defaults, *filter(None, node.args.kw_defaults)):
            yield from find_free_names(default, bound)
        own = {argument.arg for argument in ast.walk(node.args) if isinstance(argument, ast.arg)}
        yield from find_free_names(node.body, bound | own)
    elif isinstance(node, (ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
        for generator in node.generators:
            yield from find_free_names(generator.iter, bound)
            bound = bound | {name.id for name in ast.walk(generator.target) if isinstance(name, ast.Name)}
            for test in generator.ifs:
                yield from find_free_names(test, bound)
        for part in (node.key, node.value) if isinstance(node, ast.DictComp) else (node.elt,):
            yield from find_free_names(part, bound)
    else:
        for child in ast.iter_child_nodes(node):
            yield from find_free_names(child, bound)


def find_chain(code, name):
    """What an expression asks of one of its names, as far as that is written with dots: `shared.text.tidy`."""
    parents = {part.value: part for part in ast.walk(code) if isinstance(part, ast.Attribute)}
    said = name.id
    while name := parents.get(name):
        said += f".{name.attr}"
    return said


def squeeze(text):
    """On one line, for a title."""
    return " ".join(text.split())


# Functions ---------------------------------------------------------------------------------


def read_parameters(arguments, lines, *, skip=0):
    """The parameters of a function as they are written, in order."""
    def describe(argument, kind, default=None):
        return Parameter(argument.arg, kind, squeeze(lines.cut(default)) if default else None,
                         squeeze(lines.cut(argument.annotation)) if argument.annotation else "")

    plain = [*arguments.posonlyargs, *arguments.args]
    defaults = [None] * (len(plain) - len(arguments.defaults)) + arguments.defaults
    found = [describe(argument, "positional" if index < len(arguments.posonlyargs) else "plain", default)
             for index, (argument, default) in enumerate(zip(plain, defaults))][skip:]
    if arguments.vararg:
        found.append(describe(arguments.vararg, "rest"))
    found += [describe(argument, "named", default)
              for argument, default in zip(arguments.kwonlyargs, arguments.kw_defaults)]
    if arguments.kwarg:
        found.append(describe(arguments.kwarg, "others"))
    return tuple(found)


def _read_class_parameters(node, lines):
    for part in node.body:
        if isinstance(part, ast.FunctionDef) and part.name in ("__init__", "__new__"):
            return read_parameters(part.args, lines, skip=1)
    return tuple(Parameter(part.target.id, "plain", squeeze(lines.cut(part.value)) if part.value else None,
                           squeeze(lines.cut(part.annotation)))
                 for part in node.body if isinstance(part, ast.AnnAssign) and isinstance(part.target, ast.Name))


def _read_outputs(node, lines):
    """A name for each part that a function returns, or () if it returns one thing."""
    waiting, returned = [*node.body], []
    while waiting:
        part = waiting.pop()
        if isinstance(part, ast.Return) and part.value and not (
                isinstance(part.value, ast.Constant) and part.value.value is None):
            returned.append(part.value)
        elif not isinstance(part, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef, ast.Lambda)):
            waiting.extend(ast.iter_child_nodes(part))
    for one in returned:  # `return (text, None) if is_urgent else (None, text)`
        if isinstance(one, ast.IfExp):
            returned += [one.body, one.orelse]
    returned = [one for one in returned if not isinstance(one, ast.IfExp)]
    if not returned or not all(isinstance(one, ast.Tuple) and len(one.elts) == len(returned[0].elts) > 1
                               for one in returned):
        return ()
    said = [{piece.id for piece in pieces if isinstance(piece, ast.Name)}
            for pieces in zip(*(one.elts for one in returned))]
    return tuple(next(iter(names)) if len(names) == 1 and said.count(names) == 1 else f"{node.name}_{number}"
                 for number, names in enumerate(said, 1))


def _describe(node, lines):
    marks = {lines.cut(mark).rpartition(".")[2] for mark in node.decorator_list}
    outputs = ()
    if isinstance(node, ast.ClassDef):
        kind, parameters = "class", _read_class_parameters(node, lines)
    else:
        outputs = _read_outputs(node, lines)
        kind = next((kind for kind in ("graph", "effect") if kind in marks), "function")
        parameters = read_parameters(node.args, lines)
    first = min([node.lineno, *(mark.lineno for mark in node.decorator_list)])
    return Function(node.name, kind, parameters, ast.get_docstring(node) or "", node.lineno, node.end_lineno,
                    lines.at(first, 0), lines.at(node.end_lineno, node.end_col_offset), outputs)


# Graphs ------------------------------------------------------------------------------------


NOT_WIRING = {
    ast.If: "if", ast.For: "for", ast.While: "while", ast.With: "with", ast.Try: "try", ast.Match: "match",
    ast.AsyncFor: "async for", ast.AsyncWith: "async with", ast.Raise: "raise", ast.Assert: "assert",
    ast.Delete: "del", ast.Global: "global", ast.Nonlocal: "nonlocal",
}


class _Body:
    """Reads the lines of one graph from the top, and knows what each name stands for by then."""

    def __init__(self, lines, function, node, joints, known):
        """`known` are the names that mean something outside of the graph, or None if we cannot tell."""
        self.lines, self.function, self.joints, self.known = lines, function, joints, known
        self.missing = []
        self.nodes, self.statements = {}, []
        self.scope = {}  # Each wire to the node that makes it, and which part of what that gives.
        self.statement = None
        self.node = node
        self.body = node.body[int(ast.get_docstring(node, clean=False) is not None):]
        self.later = {name.id for part in self.body for name in ast.walk(part)
                      if isinstance(name, ast.Name) and isinstance(name.ctx, ast.Store)}

    def refuse(self, node, why):
        raise Refused(node.lineno, why)

    def add(self, expression, kind, title, arguments=(), *, names=(), unpacks=False, code=None):
        base = next((name for name in names if name != "_"), None) or title
        id, number = base, 2
        while id in self.nodes:
            id, number = f"{base}#{number}", number + 1
        self.nodes[id] = Node(id, kind, title, arguments, names=names, unpacks=unpacks, code=code,
                              span=self.lines.span(expression), line=expression.lineno, statement=self.statement)
        return id

    # Expressions --------------------------------------------------------------------------

    def mentions(self, expression):
        return any(name.id in self.scope for name in find_free_names(expression))

    def check(self, expression):
        """Refuse what has no place in a graph, wherever it is in a line."""
        for part in ast.walk(expression):
            if isinstance(part, ast.NamedExpr):
                self.refuse(part, f"give `{part.target.id}` a line of its own: `{part.target.id} = …`.")
            if isinstance(part, (ast.Await, ast.Yield, ast.YieldFrom)):
                word = "await" if isinstance(part, ast.Await) else "yield"
                self.refuse(part, f"write this without `{word}`. The graph does the waiting.")
        for name in find_free_names(expression):
            if name.id in self.scope:
                continue
            if name.id in self.later:
                makes = any(isinstance(part, ast.Call) and part.func is name for part in ast.walk(expression))
                self.refuse(name, f"`{name.id}` is a function and a wire here. Give the wire another name."
                            if makes else f"`{name.id}` is used before it is made.")
            if self.known is not None and name.id not in self.known:
                self.missing.append(Missing(name.id, name.lineno))

    def take(self, expression, kind, key, outer=None, *, is_node=False):
        """One input: a wire, a node of its own, or a setting that mentions no wire."""
        node, slot = None, None
        if isinstance(expression, ast.Name) and expression.id in self.scope:
            node, slot = self.scope[expression.id]
        elif is_node or self.mentions(expression):
            node = self.read(expression)
        return Argument(kind, key, node, slot, squeeze(self.lines.cut(expression)), (self.lines.span(expression),),
                        self.lines.span(outer or expression), None if node else expression)

    def read(self, expression, names=(), unpacks=False):
        """Make the node of an expression, after those that are nested in it."""
        text = squeeze(self.lines.cut(expression))
        shape = dict(names=names, unpacks=unpacks)
        if isinstance(expression, ast.BoolOp) and isinstance(expression.op, ast.Or) and self.mentions(expression):
            operands = [self.take(part, "choice", index) for index, part in enumerate(expression.values)]
            return self.add(expression, "or", "or", operands, **shape)
        if self.is_list(expression):
            parts = [self.take(part, "choice", index) for index, part in enumerate(expression.elts)]
            return self.add(expression, "list", text, parts, **shape)
        if isinstance(expression, ast.Call) and not self.mentions(expression.func):
            arguments = [self.take(part.value, "spread", index, part) if isinstance(part, ast.Starred)
                         else self.take(part, "at", index) for index, part in enumerate(expression.args)]
            arguments += [self.take(part.value, "named" if part.arg else "spread named", part.arg or "**", part)
                          for part in expression.keywords]
            title = squeeze(self.lines.cut(expression.func))
            return self.add(expression, "call", title, arguments, code=expression.func, **shape)
        found = []
        code = self.lift(expression, found, False, top=True)
        return self.add(expression, "expression", text, self.gather(found), code=code, **shape)

    def is_list(self, expression):
        """A list of wires holds those that brought something, so it is a node of its own."""
        return isinstance(expression, ast.List) and self.mentions(expression) and not any(
            isinstance(part, ast.Starred) for part in expression.elts)

    def gather(self, found):
        """The inputs of an expression: each wire once, with every place that mentions it, and nested nodes."""
        wires = {}
        for name, node, slot, expression in found:
            wires.setdefault(name, (node, slot, []))[2].append(expression)
        return [Argument("mention", name, node, slot, squeeze(self.lines.cut(places[0])),
                         tuple(map(self.lines.span, places)), self.lines.span(places[0]), None)
                for name, (node, slot, places) in wires.items()]

    def lift(self, expression, found, lazy, *, top=False):
        """Copy an expression, with a name in place of each node that is nested in it.

        Python does not always reach what is inside of `… if … else …`, `and`, a lambda or a comprehension.
        That stays as it is and runs as ordinary Python, together with the rest of the expression.
        """
        if isinstance(expression, ast.Name):
            if expression.id in self.scope and isinstance(expression.ctx, ast.Load):
                found.append((expression.id, *self.scope[expression.id], expression))
            return expression
        is_call = isinstance(expression, ast.Call) and not self.mentions(expression.func) and self.mentions(expression)
        is_choice = isinstance(expression, ast.BoolOp) and isinstance(expression.op, ast.Or) \
            and self.mentions(expression)
        if lazy:
            if is_call and self.lines.cut(expression.func) in self.joints:
                name = self.lines.cut(expression.func)
                self.refuse(expression, f"`{name}(…)` cannot wait inside of this. Give it a line of its own.")
        elif not top and (is_call or is_choice or self.is_list(expression)):
            node = self.read(expression)
            name = f"_{len(found) + 1}"
            found.append((name, node, None, expression))
            return ast.copy_location(ast.Name(name, ast.Load()), expression)

        if isinstance(expression, (ast.Lambda, ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
            for name in find_free_names(expression):
                if name.id in self.scope:
                    found.append((name.id, *self.scope[name.id], name))
            for part in ast.walk(expression):
                if isinstance(part, ast.Call) and self.lines.cut(part.func) in self.joints and self.mentions(part):
                    self.lift(part, [], True)
            return expression
        late = {ast.IfExp: ("body", "orelse")}.get(type(expression), ())
        fields = {}
        for field, value in ast.iter_fields(expression):
            if isinstance(value, ast.expr):
                fields[field] = self.lift(value, found, lazy or field in late)
            elif isinstance(value, list):
                skips = isinstance(expression, ast.BoolOp)  # The right side of `and`.
                fields[field] = [self.lift(part, found, lazy or skips and index > 0) if isinstance(part, ast.expr)
                                 else self.lift_keyword(part, found, lazy) for index, part in enumerate(value)]
            else:
                fields[field] = value
        return ast.copy_location(type(expression)(**fields), expression)

    def lift_keyword(self, part, found, lazy):
        if not isinstance(part, ast.keyword):
            return part
        return ast.copy_location(ast.keyword(part.arg, self.lift(part.value, found, lazy)), part)

    # Lines --------------------------------------------------------------------------------

    def read_parameters(self):
        for parameter in self.function.parameters:
            if parameter.kind in REST:
                self.refuse(self.node, "a graph takes a fixed number of inputs.")
        arguments = self.node.args
        for argument in (*arguments.posonlyargs, *arguments.args, *arguments.kwonlyargs):
            self.scope[argument.arg] = self.add(argument, "input", argument.arg, names=(argument.arg,)), None

    def read_targets(self, target):
        """The names on the left side of `=`, and whether each takes a part."""
        if isinstance(target, ast.Name):
            return (target.id,), False
        if isinstance(target, (ast.Tuple, ast.List)):
            for part in target.elts:
                if not isinstance(part, ast.Name):
                    self.refuse(part, f"`{self.lines.cut(part)}` is not a plain name for a wire.")
            return tuple(part.id for part in target.elts), True
        self.refuse(target, f"`{self.lines.cut(target)}` is not a plain name for a wire.")

    def bind(self, names, unpacks, node):
        for slot, name in enumerate(names):
            if name != "_":
                self.scope[name] = node, slot if unpacks else None

    def read_statement(self, part):
        names, unpacks, kind, value, targets = (), False, "bare", None, ()
        if isinstance(part, ast.Assign):
            if len(part.targets) > 1:
                self.refuse(part, "bind one name at a time.")
            (names, unpacks), kind, value = self.read_targets(part.targets[0]), "bind", part.value
            targets = part.targets[0].elts if unpacks else part.targets
        elif isinstance(part, ast.AnnAssign) and part.value and isinstance(part.target, ast.Name):
            names, kind, value, targets = (part.target.id,), "bind", part.value, [part.target]
        elif isinstance(part, ast.Expr):
            value = part.value
        elif isinstance(part, ast.Return):
            kind, value = "return", part.value
        elif isinstance(part, ast.AugAssign):
            left = self.lines.cut(part.target)
            self.refuse(part, f"write `{left} = {left} …` instead, so that a wire starts here.")
        elif isinstance(part, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            self.refuse(part, f"move `{part.name}` out of the graph, to the top level of the file.")
        elif isinstance(part, (ast.Import, ast.ImportFrom)):
            self.refuse(part, "move this import to the top of the file.")
        elif type(part) in NOT_WIRING:
            self.refuse(part, f"`{NOT_WIRING[type(part)]}` is not wiring. Put it in a function, and call that here.")
        else:
            self.refuse(part, "a graph can only bind, call and return.")
        self.statement = len(self.statements)
        node = None
        if value:
            self.check(value)
            if kind == "return":
                node = self.read_return(part, value)
            else:
                node = self.read(value, names, unpacks)
        self.bind(names, unpacks, node)
        start, end = self.lines.span(part)
        self.statements.append(Statement(kind, names, node, start, end, part.lineno, part.end_lineno,
                                         tuple(map(self.lines.span, targets))))

    def read_return(self, part, value):
        several = isinstance(value, ast.Tuple)
        pieces = value.elts if several else [value]
        arguments = [self.take(piece, "choice", index, is_node=isinstance(piece, ast.Call))
                     for index, piece in enumerate(pieces)]
        return self.add(part, "return", "return", arguments, unpacks=several)

    def build(self):
        if isinstance(self.node, ast.AsyncFunctionDef):
            self.refuse(self.node, "write `def`. The graph does the waiting.")
        self.read_parameters()
        for part in self.body:
            if self.statements and self.statements[-1].kind == "return":
                self.refuse(part, "nothing after the return would run.")
            if not isinstance(part, ast.Pass):
                self.read_statement(part)
        return Graph(self.function, self.nodes, self.statements, [self.lines.span(part) for part in self.node.body],
                     self.missing)


# Files -------------------------------------------------------------------------------------


JOINTS = "first", "within"
LIBRARY = "gruve.nodes"
MAKES_NAMES = {"globals", "exec", "__getattr__"}  # A file that uses one of these can have names that it never shows.


def _read_import(module, part, lines):
    span = lines.span(part)
    module.last_import = span
    for alias in part.names:
        if isinstance(part, ast.Import):
            name, source = alias.asname or alias.name.partition(".")[0], alias.name
            module.imports[name] = Import(source if alias.asname else name, None, part.lineno, *span)
        elif alias.name == "*":
            module.has_library |= part.module == LIBRARY
        else:
            source = "." * part.level + (part.module or "")
            module.imports[alias.asname or alias.name] = Import(source, alias.name, part.lineno, *span)


def _find_names(module):
    """Every name that the top level of a file gives a meaning to. None if there may be some that we do not see."""
    for part in ast.walk(module.tree):
        if isinstance(part, ast.ImportFrom) and part.names[0].name == "*" and part.module != LIBRARY \
                or getattr(part, "id", getattr(part, "name", "")) in MAKES_NAMES:
            return None
    try:
        symbols = symtable.symtable(module.text, "", "exec").get_symbols()
    except SyntaxError:  # Such as an `await` in the wrong place, which has a better explanation further down.
        return None
    names = {one.get_name() for one in symbols if one.is_assigned() or one.is_imported() or one.is_namespace()}
    return names | {*(sys.modules[LIBRARY].__all__ if module.has_library else ())}


def read(text):
    """Everything about one file that can be known without running it. Raises Refused for a syntax error."""
    try:
        tree = ast.parse(text)
    except SyntaxError as error:
        raise Refused(error.lineno or 1, f"{error.msg}.") from None
    except (ValueError, RecursionError) as error:
        raise Refused(1, f"{error}.") from None
    lines = Lines(text)
    module = Module(text, lines, tree)
    definitions = {}
    for part in tree.body:
        if isinstance(part, (ast.Import, ast.ImportFrom)):
            _read_import(module, part, lines)
        elif isinstance(part, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            module.functions[part.name] = _describe(part, lines)
            definitions[part.name] = part
        elif isinstance(part, (ast.Assign, ast.AnnAssign)):
            for target in part.targets if isinstance(part, ast.Assign) else [part.target]:
                module.constants |= {name.id for name in ast.walk(target) if isinstance(name, ast.Name)}
    joints = {name for name in JOINTS if module.has_library and name not in module.functions
              and name not in module.imports}
    joints |= {name for name, source in module.imports.items() if source.module == LIBRARY and source.name in JOINTS}
    graphs = [name for name, function in module.functions.items() if function.kind == "graph"]
    module.names = _find_names(module)
    known = None if module.names is None else module.names | {*dir(builtins), "__file__"}
    for name in graphs:
        try:
            module.graphs[name] = _Body(lines, module.functions[name], definitions[name], joints, known).build()
        except Refused as problem:
            module.graphs[name] = problem
    return module
