"""Change a graph by editing its text, and leave the rest of the file as it is.

Each public method of Sketch is something that a person does on the canvas. It rewrites only the places it
has to, so comments, blank lines and the way a line is written stay. The text is read again after every
change, and one that cannot be drawn is refused before anybody sees it.
"""
import ast
import builtins
import json
import keyword
import re

from . import reader
from .ports import choose_port, find_ports

# What the wire from a function of the library is called at first. Others are called after their function.
WIRES = {"ask": "answer", "first": "quickest", "within": "in_time", "each": "results", "score": "scores",
         "prompt": "instructions"}
# Expressions that stay whole when something is written behind them.
WHOLE = ast.Call, ast.Name, ast.Attribute, ast.Subscript, ast.Constant, ast.JoinedStr, ast.List, ast.Dict, ast.Set, \
    ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp


class CannotEdit(Exception):
    """This is not possible. The message says why, to the person who tried."""


def is_name(text):
    return text.isidentifier() and not keyword.iskeyword(text)


def find_in_file(module, title):
    """The function that a title means, as far as this file alone can say."""
    return module.functions.get(title)


class Sketch:
    """One graph of a file while it is changed. `text` is the result, and `selected` the node to look at then."""

    def __init__(self, text, name, find=find_in_file):
        self.name, self.find, self.selected = name, find, None
        self.held = {}  # Nodes that we work with, by their place. The place follows every change.
        self.pinned = {}  # The held nodes that were put somewhere on the canvas by hand, and where.
        self.newline = "\r\n" if "\r\n" in text else "\n"
        self.load(text)
        self.pin({id: place for id, place in read_pins(text).get(name, {}).items() if id in self.graph.nodes})

    # The text ----------------------------------------------------------------------------

    def load(self, text):
        try:
            module = reader.read(text)
            graph = module.graphs.get(self.name)
            if isinstance(graph, reader.Refused):
                raise graph
        except reader.Refused as problem:
            raise CannotEdit(f"Line {problem.line}: {problem.why}") from None
        if graph is None:
            raise CannotEdit(f"There is no graph `{self.name}` in this file.")
        self.text, self.module, self.graph = text, module, graph

    def apply(self, *edits):
        """Replace places (start, end, new text). The nodes that we hold keep pointing at the same code."""
        def follow(place, is_end):
            moved = 0
            for start, end, new in edits:
                if end <= place and (start < end or start < place or not is_end):
                    moved += len(new) - (end - start)
            return place + moved

        edits = sorted(edits)
        pieces, last = [], 0
        for start, end, new in edits:
            pieces += [self.text[last:start], new]
            last = end
        self.held = {key: (follow(start, False), follow(end, True)) for key, (start, end) in self.held.items()}
        self.load("".join([*pieces, self.text[last:]]))

    def hold(self, key, id):
        self.held[key] = self.graph.nodes[id].span
        return key

    def held_node(self, key):
        """The node as it is now."""
        found = [node for node in self.graph.nodes.values() if node.span == self.held[key]]
        if not found:
            raise CannotEdit("This change would lose the node. Please edit the line itself.")
        return found[0]

    def find_function(self, node):
        return self.find(self.module, node.title) if node.kind == "call" else None

    def find_ports(self, node):
        return find_ports(node, self.find_function(node))

    # Names -------------------------------------------------------------------------------

    def is_taken(self, name):
        module = self.module
        wires = {name for node in self.graph.nodes.values() for name in node.names}
        return (name in wires or name in module.functions or name in module.imports or name in module.constants
                or hasattr(builtins, name) or module.has_library and self.find(module, name) is not None
                or keyword.iskeyword(name))

    def make_name(self, wish, *others):
        """The wish itself if it is free, or else with a number."""
        wish = re.sub(r"\W+", "_", wish).strip("_") or "text"
        wish = wish if not wish[0].isdigit() else f"_{wish}"
        name, number = wish, 2
        while self.is_taken(name) or name in others:
            name, number = f"{wish}_{number}", number + 1
        return name

    def name_wires(self, title, function=None):
        """Names for what a new node gives: one, or one for each part of a tuple."""
        if function and function.outputs:
            names = []
            for wish in function.outputs:
                names.append(self.make_name(wish, *names))
            return names
        last = title.rpartition(".")[2]
        return [self.make_name(WIRES.get(last, f"{last}_out" if is_name(last) else "text"))]

    def make_unique(self):
        """Names that are bound again get a number, so that lines can move without changing what they mean."""
        seen, edits = set(), []
        for node in self.graph.nodes.values():
            for slot, name in enumerate(node.names):
                if name in seen and name != "_":
                    new, number = f"{name}_2", 2
                    while new in seen or self.is_taken(new):
                        number += 1
                        new = f"{name}_{number}"
                    seen.add(new)
                    edits += self.rename_edits(node, slot, new)
                seen.add(name)
        if edits:
            self.apply(*edits)

    def rename_edits(self, node, slot, new):
        if node.kind == "input":
            start = node.span[0]
            places = [(start, start + len(node.names[0]))]
        else:
            places = [self.graph.statements[node.statement].targets[slot]]
        for user, index in self.graph.users.get((node.id, slot if node.unpacks else None), ()):
            places += self.graph.nodes[user].arguments[index].spans
        return [(start, end, new) for start, end in dict.fromkeys(places)]

    # Lines -------------------------------------------------------------------------------

    @property
    def indent(self):
        start = self.graph.parts[0][0]
        before = self.text[:start].splitlines()[-1] if start else ""
        return before if before and not before.strip() else "    "

    def give_lines(self):
        """Put everything in the body on a line of its own, so that lines can come and go."""
        parts, edits, last = self.graph.parts, [], None
        for start, end in parts:
            before = self.find_line(self.module.lines.find_line(start)) if last is None else last
            between = self.text[before:start]
            if last is None and between.strip():      # def process(heard): return paste(heard)
                edits.append((before + len(between.rstrip()), start, self.newline + self.indent))
            elif last is not None and "\n" not in between and "\r" not in between:  # a = b; c = d
                edits.append((before, start, self.newline + self.indent))
            last = end
        if edits:
            self.apply(*edits)

    def find_line(self, line):
        """Where a line starts, counted from 1. After the last one, the end of the text."""
        starts = self.module.lines.starts
        return starts[line - 1] if line <= len(starts) else len(self.text)

    def is_line_start(self, place):
        return self.text[:place].endswith(("\n", "\r"))

    def find_chunk(self, index):
        """The lines of a statement, with the comment right above it."""
        statement = self.graph.statements[index]
        first = statement.line
        while self.text[self.find_line(first - 1):self.find_line(first)].lstrip().startswith("#"):
            first -= 1
        return self.find_line(first), self.find_line(statement.end_line + 1)

    def add_line(self, code, before=None):
        """Add a statement, in front of the one with this index or else at the end, but before the return."""
        statements = self.graph.statements
        if before is None:
            before = len(statements) - bool(statements and statements[-1].kind == "return")
        if before < len(statements):
            place = self.find_chunk(before)[0]
            self.apply((place, place, f"{self.indent}{code}{self.newline}"))
            return
        start, end = self.graph.parts[-1]
        if self.text[start:end] == "pass":
            self.apply((start, end, code))
            return
        line = self.module.lines.find_line(end)
        place = self.find_line(line + 1)
        line = f"{self.indent}{code}"
        self.apply((place, place, line + self.newline if self.is_line_start(place) else self.newline + line))

    def remove_line(self, index):
        """Take a statement out. A comment above it stays, because we cannot know what it is about."""
        statement = self.graph.statements[index]
        if len(self.graph.parts) == 1:
            self.apply((statement.start, statement.end, "pass"))
        else:
            self.apply((self.find_line(statement.line), self.find_line(statement.end_line + 1), ""))

    def find_line_inputs(self, index):
        """The statements that one needs directly."""
        return {self.graph.nodes[argument.node].statement for node in self.graph.nodes.values()
                if node.statement == index for argument in node.arguments
                if argument.node is not None} - {None, index}

    def move_behind(self, key, other):
        """Order the lines so that `key` comes after `other`, together with what depends on it."""
        first, last = self.held_node(key).statement, self.held_node(other).statement
        if last is None or first > last:
            return
        self.make_unique()
        moving = [first]
        for index in range(first + 1, last + 1):
            if self.find_line_inputs(index) & {*moving}:
                moving.append(index)
        chunks = [self.find_chunk(index) for index in moving]
        place = self.find_chunk(last)[1]
        break_before = "" if self.is_line_start(place) else self.newline
        moved = "".join(self.text[start:end] for start, end in chunks)
        # What we hold inside of the moved lines goes with them, which `apply` cannot know.
        inside = {}
        for name, (start, end) in self.held.items():
            before = 0
            for first_place, last_place in chunks:
                if first_place <= start < last_place:
                    inside[name] = before + start - first_place, before + end - first_place
                before += last_place - first_place
        gone = sum(end - start for start, end in chunks)
        self.apply(*((start, end, "") for start, end in chunks), (place, place, break_before + moved))
        new_place = place - gone + len(break_before)
        self.held |= {name: (new_place + start, new_place + end) for name, (start, end) in inside.items()}

    # Wires -------------------------------------------------------------------------------

    def find_sources(self, id):
        """Every node that one needs, however far up."""
        found, waiting = set(), [id]
        while waiting:
            for argument in self.graph.nodes[waiting.pop()].arguments:
                if argument.node is not None and argument.node not in found:
                    found.add(argument.node)
                    waiting.append(argument.node)
        return found

    def describe(self, node):
        return f"`{node.names[0]}`" if node.names else f"`{node.title}`"

    def give_line(self, key, names=None):
        """Name what a node gives. One that is nested in another line gets a line of its own for that."""
        node = self.held_node(key)
        if node.names:
            return
        names = names or self.name_wires(node.title, None)
        statement = self.graph.statements[node.statement]
        text, bound = self.text[slice(*node.span)], ", ".join(names)
        if statement.kind == "bare" and statement.node == node.id:
            self.apply((statement.start, statement.start, f"{bound} = "))
            return
        before, after = f"{self.indent}{bound} = ", self.newline
        if self.newline in text and node.kind in ("or", "expression"):
            before, after = f"{before}(", f"){after}"
        place = self.find_chunk(node.statement)[0]
        # What we hold inside of this node goes with its text, which `apply` cannot know.
        moved = place + len(before) - node.span[0]
        inside = {other: (start + moved, end + moved) for other, (start, end) in self.held.items()
                  if node.span[0] <= start and end <= node.span[1]}
        self.apply((place, place, before + text + after), (*node.span, names[0]))
        self.held |= inside

    def bring(self, source, slot, target):
        """Make a wire usable in the line of another node, and give its name there. Both are held keys."""
        from_node, to_node = self.held_node(source), self.held_node(target)
        if from_node.id == to_node.id or to_node.id in self.find_sources(from_node.id):
            raise CannotEdit(f"{self.describe(from_node)} already needs {self.describe(to_node)}, "
                             "so this would go in a circle.")
        self.give_lines()
        self.give_line(source)
        self.move_behind(target, source)
        node, line = self.held_node(source), self.held_node(target).statement
        name, after = node.names[slot or 0], -1 if node.statement is None else node.statement
        if any(name in statement.names for statement in self.graph.statements[after + 1:line]):
            self.make_unique()  # The name means something else by then.
        return self.held_node(source).names[slot or 0]

    def connect(self, source, slot, target, port, join="replace"):
        """Let a wire end at an input, by the name of its port.

        `join` is for what ends there already: 'replace' it, or keep both as 'new or old', 'old or new' or 'first'.
        """
        self.hold("source", source), self.hold("target", target)
        index = self.find_input("target", port)
        name = self.bring("source", slot, "target")

        def get_now():
            return None if index is None else self.held_node("target").arguments[index]

        now = get_now()
        if now and now.kind == "mention" and join != "replace":
            word = "first" if join == "first" else "or"
            raise CannotEdit(f"`{now.text}` is part of a longer expression. Write the `{word}` in its line.")
        if now and now.node is not None and join == "replace" and not self.graph.find_wire(now.node, now.slot):
            self.give_line(self.hold("old", now.node))  # What was here keeps its node.
            name = self.held_node("source").names[slot or 0]
            now = get_now()
        if not now:
            self.add_input("target", port, name)
        else:
            if join == "new or old":
                name = f"{name} or {self.keep_whole(now)}"
            elif join == "old or new":
                name = f"{self.keep_whole(now)} or {name}"
            elif join == "first":
                old = self.text[slice(*now.spans[0])]
                name = f"{self.use_library('first')}({old}, {name})"
                now = get_now()
            self.apply(*((start, end, name) for start, end in now.spans))
        self.selected = self.held_node("target").id

    def find_input(self, key, name):
        """Which argument an input is now, or None if it is open. The name of an input can change with its wire."""
        node = self.held_node(key)
        port = next((port for port in self.find_ports(node) if port.name == name), None)
        if not port:
            raise CannotEdit(f"{self.describe(node)} has no input `{name}`.")
        return port.argument

    def keep_whole(self, argument):
        text = self.text[slice(*argument.spans[0])]
        return text if isinstance(ast.parse(f"({text})", mode="eval").body, (*WHOLE, ast.BoolOp)) else f"({text})"

    def widen(self, span, limits):
        """A place with the parentheses around it, which Python does not count."""
        start, end = span
        while True:
            left = len(self.text[limits[0]:start].rstrip()) + limits[0] - 1
            right = limits[1] - len(self.text[end:limits[1]].lstrip())
            if left < limits[0] or right >= limits[1] or self.text[left] != "(" or self.text[right] != ")":
                return start, end
            start, end = left, right + 1

    def find_inside(self, node):
        """The place between the parentheses of a call, or the brackets of a list."""
        start, end = node.span
        if node.kind == "call":
            place = self.module.lines.span(node.code)[1]
            while self.text[place] != "(":
                place += 1
            return place + 1, end - 1
        return (start + 1, end - 1) if node.kind == "list" else (start, end)

    def find_places(self, node):
        """Each argument with its keyword and parentheses."""
        inside = self.find_inside(node)
        return [self.widen(argument.outer, inside) for argument in node.arguments]

    def add_input(self, key, port_name, name):
        node = self.held_node(key)
        places, ports = self.find_places(node), self.find_ports(node)
        port = next(port for port in ports if port.name == port_name)
        if node.kind in ("or", "return"):
            text = f" or {name}" if node.kind == "or" else f", {name}" if places else f" {name}"
            self.apply((node.span[1], node.span[1], text))
            self.held[key] = self.held[key][0], self.held[key][1] + len(text)
        elif node.kind == "list" or not port.parameter:
            place = places[-1][1] if places else self.find_inside(node)[0]
            self.apply((place, place, f", {name}" if places else name))
        else:
            self.add_to_call(node, places, port, name)

    def add_to_call(self, node, places, port, name):
        parameter, function = port.parameter, self.find_function(node)
        plain = [one for one in function.parameters if one.kind in ("plain", "positional")]
        behind = [place for place, argument in zip(places, node.arguments) if argument.kind in ("at", "spread")]
        has_spread = any(argument.kind == "spread" for argument in node.arguments)
        if parameter.kind == "rest":
            if len(behind) < len(plain) and not has_spread:
                raise CannotEdit(f"Connect `{plain[len(behind)].name}` first. It comes before `{parameter.name}`.")
            is_next = True
        else:
            is_next = not has_spread and parameter in plain and plain.index(parameter) == len(behind)
        if parameter.kind == "positional" and not is_next:
            raise CannotEdit(f"Connect `{plain[len(behind)].name}` first. `{parameter.name}` has no keyword.")
        if is_next and (parameter.default is None or parameter.kind != "plain"):
            place = behind[-1][1] if behind else self.find_inside(node)[0]
            text = f", {name}" if behind else f"{name}, " if places else name
        else:
            place = places[-1][1] if places else self.find_inside(node)[0]
            text = f", {parameter.name}={name}" if places else f"{parameter.name}={name}"
        self.apply((place, place, text))

    def disconnect(self, target, port):
        """Take the wire out of an input. The node that it came from stays."""
        self.hold("target", target)
        index = self.find_input("target", port)
        if index is None:
            return
        argument = self.held_node("target").arguments[index]
        if argument.kind == "mention":
            title = self.held_node("target").title
            raise CannotEdit(f"`{argument.text}` is part of `{title}`. Change that line instead.")
        self.give_lines()
        self.selected = None
        argument = self.held_node("target").arguments[index]
        if argument.node is not None and not self.graph.find_wire(argument.node, argument.slot):
            self.give_line(self.hold("old", argument.node))
        self.take_out("target", index)
        if any(node.span == self.held["target"] for node in self.graph.nodes.values()):
            self.selected = self.held_node("target").id

    def take_out(self, key, index):
        """Remove one argument from the text of a node."""
        lonely = self.find_lonely(self.held_node(key))
        if lonely:
            self.give_line(self.hold("lonely", lonely.id))
        node = self.held_node(key)
        places = self.find_places(node)
        if node.kind == "or" and len(places) == 2:
            self.replace_node(node, node.arguments[1 - index])
            return
        if node.kind == "or":
            is_last = index + 1 == len(places)
            self.apply((places[index - 1][1], places[index][1], "") if is_last
                       else (places[index][0], places[index + 1][0], ""))
            return
        if node.kind == "return" and len(places) == 1:
            self.remove_line(node.statement)
            return
        edits = self.name_followers(node, index, places) if node.kind == "call" else []
        if index + 1 < len(places):
            edits.append((places[index][0], places[index + 1][0], ""))
        else:
            start = places[index - 1][1] if index else places[index][0]
            end = places[index][1]
            limit = self.find_inside(node)[1]
            if not index and self.text[end:limit].lstrip().startswith(","):
                end = limit
            edits.append((start, end, ""))
        self.apply(*edits)

    def find_lonely(self, node):
        """The nested call that has no wire left once this node loses one, or None.

        It needs a line, because without any wire it would look like a setting of the node that it is written in.
        """
        while not node.names and len([one for one in node.arguments if one.node is not None]) == 1:
            users = self.graph.find_users(node.id)
            if not users or self.graph.nodes[users[0][0]].kind == "return" and node.kind == "call":
                return None
            if node.kind == "call":
                return node
            node = self.graph.nodes[users[0][0]]
        return None

    def name_followers(self, node, index, places):
        """Keywords for the arguments that would otherwise move up into the gap."""
        argument, function = node.arguments[index], self.find_function(node)
        followers = [one for one in node.arguments[index + 1:] if one.kind in ("at", "spread")]
        if argument.kind not in ("at", "spread") or not followers:
            return []
        plain = [one for one in function.parameters if one.kind in ("plain", "positional")] if function else []
        if function and (argument.kind == "spread" or argument.key >= len(plain)):
            return []  # One of *these, which may move up.
        edits = []
        for one in followers:
            if one.kind == "spread" or one.key >= len(plain) or plain[one.key].kind == "positional":
                raise CannotEdit(f"`{one.text}` would take the place of `{argument.text}`. Change the line instead.")
            start = places[node.arguments.index(one)][0]
            edits.append((start, start, f"{plain[one.key].name}="))
        return edits

    # Nodes -------------------------------------------------------------------------------

    def add(self, code, *, function=None, source=None, slot=None, before=None):
        """Add a node on a line of its own: a call like `tidy()`, or any expression.

        With a source, its wire goes to the first fitting input. With `before`, the line goes in front of that node.
        """
        self.give_lines()
        for key, id in ("source", source), ("before", before):
            if id is not None:
                self.hold(key, id)
        is_effect = function and function.kind == "effect"
        names = [] if is_effect and not before else self.name_wires(re.split(r"[(\[\s]", code)[0], function)
        line = f"{', '.join(names)} = {code}" if names else code
        statement = self.held_node("before").statement if before is not None else None
        self.add_line(line, statement)
        added = next(self.graph.nodes[one.node] for one in reversed(self.graph.statements)
                     if self.text[one.start:one.end] == line)
        self.selected = added.id
        if source is not None:
            self.hold("added", added.id)
            port = choose_port(self.find_ports(added))
            if port:
                self.connect(self.held_node("source").id, slot, added.id, port.name)
                self.selected = self.held_node("target").id
        return names

    def insert(self, target, port, code, function=None):
        """Put a node into the wire that ends at this input."""
        self.hold("consumer", target)
        index = self.find_input("consumer", port)
        argument = None if index is None else self.held_node("consumer").arguments[index]
        if not argument or argument.node is None:
            raise CannotEdit("There is no wire at this input.")
        self.hold("maker", argument.node)
        slot = argument.slot
        self.give_lines()
        self.give_line("maker")
        self.add(code, function=function or None, source=self.held_node("maker").id, slot=slot,
                 before=self.held_node("consumer").id)
        self.hold("new", self.selected)
        port = next(one.name for one in self.find_ports(self.held_node("consumer")) if one.argument == index)
        self.connect(self.held_node("new").id, 0 if self.held_node("new").unpacks else None,
                     self.held_node("consumer").id, port)
        self.selected = self.held_node("new").id

    def replace_node(self, node, argument):
        """Put one input in place of the node, wherever that is used."""
        start, end = argument.spans[0]
        statement = self.graph.statements[node.statement]
        is_wire = argument.node is not None and bool(self.graph.find_wire(argument.node, argument.slot))
        if statement.node != node.id or not is_wire:
            users = self.graph.find_users(node.id) if statement.node != node.id else []
            is_inside = any(self.graph.nodes[user].kind in ("or", "expression") for user, _ in users)
            is_loose = is_inside and self.keep_whole(argument) != self.text[start:end]
            self.apply((node.span[0], start, "(" * is_loose), (end, node.span[1], ")" * is_loose))
            return
        self.hold("gone", node.id), self.hold("kept", argument.node)
        self.make_unique()
        node, kept = self.held_node("gone"), self.held_node("kept")
        name = kept.names[argument.slot or 0]
        places = [place for user, index in self.graph.find_users(node.id)
                  for place in self.graph.nodes[user].arguments[index].spans]
        self.apply(*((start, end, name) for start, end in places))
        self.remove_line(self.held_node("gone").statement)

    def delete(self, id):
        """Remove a node. If it had one input, whoever used the node gets that instead."""
        node = self.graph.nodes[id]
        if node.kind == "input":
            raise CannotEdit(f"`{node.title}` is an input of the graph. Change it in the `def` line.")
        self.pinned = {key: place for key, place in self.pinned.items() if self.held[key] != node.span}
        self.hold("deleted", id)
        self.give_lines()
        node = self.held_node("deleted")
        if node.kind == "return":
            self.delete_return(node)
            return
        wires = {(argument.node, argument.slot): argument for argument in node.arguments if argument.node is not None}
        users = self.graph.find_users(node.id)
        if users and len(wires) == 1 and not node.unpacks:
            self.replace_node(node, next(iter(wires.values())))
            return
        is_nested = self.graph.statements[node.statement].node != node.id
        self.spare(node)
        while users := self.graph.find_users(self.held_node("deleted").id):
            user, index = users[0]
            argument = self.graph.nodes[user].arguments[index]
            if argument.kind == "mention":
                raise CannotEdit(f"`{argument.text}` is used in `{self.graph.nodes[user].title}`. "
                                 "Change that line first.")
            self.take_out(self.hold("user", user), index)
            if is_nested:
                return  # It was written in that very place.
        self.remove_line(self.held_node("deleted").statement)

    def delete_return(self, node):
        nested = [argument for argument in node.arguments
                  if argument.node is not None and not self.graph.find_wire(argument.node, argument.slot)]
        if len(node.arguments) == 1 and nested:  # `return paste(a)` leaves `paste(a)`.
            start, end = node.span
            said = self.text[start:end].removeprefix("return").lstrip()
            self.apply((start, end - len(said), ""))
            return
        self.spare(node)
        self.remove_line(self.held_node("deleted").statement)

    def spare(self, node):
        """Give the nodes that are written inside of this one lines of their own, so that they outlive it."""
        keys = [self.hold(("spared", argument.node), argument.node) for argument in node.arguments
                if argument.node is not None and not self.graph.find_wire(argument.node, argument.slot)]
        for key in dict.fromkeys(keys):
            self.give_line(key)

    def rename(self, id, slot, new):
        """Call a wire something else, everywhere in the graph."""
        if not is_name(new):
            raise CannotEdit(f"`{new}` cannot be a name. Use letters, digits and _, and start with a letter.")
        node = self.graph.nodes[id]
        if node.names and node.names[slot or 0] == new:
            return
        if any(new in other.names for other in self.graph.nodes.values()):
            raise CannotEdit(f"There already is a wire `{new}` here.")
        if new in self.module.functions or new in self.module.imports:
            raise CannotEdit(f"`{new}` is a function of this file.")
        self.hold("renamed", id)
        if node.names:
            self.apply(*self.rename_edits(node, slot or 0, new))
        else:
            self.give_lines()
            self.give_line("renamed", [new])
        self.selected = self.held_node("renamed").id

    def duplicate(self, id):
        """The same call once more, with a wire of its own."""
        if self.graph.nodes[id].kind in ("input", "return"):
            raise CannotEdit("Only nodes that do something can be duplicated.")
        self.hold("original", id)
        self.give_lines()
        if self.graph.statements[self.held_node("original").statement].names:
            self.make_unique()  # The copy comes behind this line, where its names could mean something else.
        node = self.held_node("original")
        text, names = self.text[slice(*node.span)], [self.make_name(name) for name in node.names]
        if not names and not self.is_effect(node):
            names = self.name_wires(node.title)
        line = f"{', '.join(names)} = {text}" if names else text
        following = self.held_node("original").statement + 1
        self.add_line(line, following if following < len(self.graph.statements) else None)
        self.selected = next(one.id for one in reversed(self.graph.nodes.values())
                             if (one.names == tuple(names) if names else one.title == node.title))

    def is_effect(self, node):
        function = self.find_function(node)
        return bool(function and function.kind == "effect")

    def fall_back(self, id, source, slot):
        """`x = ask(heard)` becomes `x = ask(heard) or heard`: use another wire if nothing comes."""
        self.hold("source", source), self.hold("target", id)
        name = self.bring("source", slot, "target")
        node = self.held_node("target")
        start, end = node.span
        if node.kind in ("call", "or", "list") or isinstance(node.code, WHOLE):
            self.apply((end, end, f" or {name}"))
        else:
            self.apply((start, start, "("), (end, end, f") or {name}"))
        self.select_at(node)

    def limit(self, id, seconds=4):
        """`x = ask(heard)` becomes `x = within(ask(heard), seconds=4)`."""
        self.hold("target", id)
        within = self.use_library("within")
        node = self.held_node("target")
        start, end = node.span
        self.apply((start, start, f"{within}("), (end, end, f", seconds={seconds})"))
        self.select_at(node)

    def select_at(self, node):
        """Select the outermost node of the line that this one was in."""
        self.selected = self.graph.statements[node.statement].node

    def split(self, id, names):
        """Give each part of a tuple its own wire. Whoever used the whole now gets the first part."""
        self.hold("split", id)
        self.give_lines()
        fresh = []
        for name in names:
            fresh.append(self.make_name(name, *fresh))
        node = self.held_node("split")
        if not node.names:
            self.give_line("split", fresh)
        else:
            target = self.graph.statements[node.statement].targets[0]
            edits = [edit for edit in self.rename_edits(node, 0, fresh[0]) if edit[:2] != target]
            self.apply((*target, ", ".join(fresh)), *edits)
        self.selected = self.held_node("split").id

    def rewrite(self, id, line):
        """Replace the whole line of a node, as somebody typed it. A wire that gets another name keeps its users."""
        index = self.graph.nodes[id].statement
        if index is None:
            raise CannotEdit("The inputs of a graph are in its `def` line.")
        statement = self.graph.statements[index]
        if not line.strip():
            self.give_lines()
            self.remove_line(index)
            return
        put = {key: node for key in self.pinned for node in self.graph.nodes.values()
               if node.statement == index and node.span == self.held[key]}
        self.apply((statement.start, statement.end, line.strip()), *self._follow_names(index, line))
        if index >= len(self.graph.statements):
            return
        self.selected = self.graph.statements[index].node
        for key, old in put.items():
            now = self.selected if old.id == statement.node else next(
                (node.id for node in self.graph.nodes.values()
                 if (node.statement, node.title) == (index, old.title)), None)
            if now:
                self.hold(key, now)
            else:
                del self.pinned[key]

    def _follow_names(self, index, line):
        """Edits for whoever uses a wire of this line, if the line that replaces it calls the wire something else."""
        try:
            part, = ast.parse(line.strip()).body
            target = part.targets[0] if isinstance(part, ast.Assign) else part.target
        except (SyntaxError, ValueError, AttributeError):
            return []  # It binds nothing, or it cannot be read, and then it is refused.
        names = [getattr(one, "id", "_") for one in getattr(target, "elts", [target])]
        statement, edits = self.graph.statements[index], []
        later = {name for other in self.graph.statements[index + 1:] for name in other.names}
        for slot, (old, new) in enumerate(zip(statement.names, names)):
            if old not in names and new not in later and new != "_":
                edits += [edit for edit in self.rename_edits(self.graph.nodes[statement.node], slot, new)
                          if edit[:2] not in statement.targets]
        return edits

    def pin(self, places):
        """Remember where nodes were put by hand: {id: (x, y)}."""
        for id, place in places.items():
            self.pinned[self.hold(("pinned", len(self.pinned)), id)] = place

    def finish(self):
        """The text in the end. A node that was put somewhere stays there, also if it has another name now."""
        ids = {node.span: node.id for node in self.graph.nodes.values()}
        places = {ids[self.held[key]]: place for key, place in self.pinned.items() if self.held[key] in ids}
        return write_pins(self.text, self.name, places)

    # Beside the graph ----------------------------------------------------------------------

    def use_library(self, name):
        """Make a function of the library available, and say what it is called here."""
        if self.module.has_library and name not in self.module.functions and name not in self.module.imports:
            return name
        return self.bring_in(reader.LIBRARY, name)

    def bring_in(self, module, name, wish=None):
        """Import a function, and say what it is called here."""
        edit, local = plan_import(self.module, module, name, wish or name, self.is_taken)
        if edit:
            self.apply(edit)
        return local

    def add_function(self, name, parameters=("text",), outputs=None):
        """Write a new function above the graph. It hands its first input on until somebody fills it in."""
        if self.is_taken(name):
            raise CannotEdit(f"`{name}` is already taken.")
        start = self.graph.function.start
        self.apply((start, start, make_function(name, parameters, self.newline) + self.newline * 3))


# Whole files -------------------------------------------------------------------------------


def make_function(name, parameters=("text",), newline="\n"):
    return f"def {name}({', '.join(parameters)}):{newline}    return {parameters[0] if parameters else 'None'}"


def make_post_processor():
    """What a new post-processor contains: words that go straight to the cursor."""
    return f"from {reader.LIBRARY} import *\n\n\n@graph\ndef process(heard):\n    return paste(heard)\n"


def add_graph(text, name="process"):
    """Add a graph at the end of a file."""
    module = _read(text)
    if name in module.functions or name in module.imports:
        raise CannotEdit(f"`{name}` is already in this file.")
    newline = "\r\n" if "\r\n" in text else "\n"
    lines = ["@graph", "def process(heard):", "    return paste(heard)"] if name == "process" \
        else ["@graph", f"def {name}(text):", "    return text"]
    comments = text[find_pins_start(text):]
    body = text[:len(text) - len(comments)].rstrip()
    text = newline * 3 * bool(body) + newline.join(lines) + newline + newline * 2 * bool(comments) + comments
    text = body + text
    module = _read(text)
    if not module.has_library:
        needed = [one for one in ("graph", "paste")[:1 + (name == "process")] if one not in module.imports]
        if len(needed) == 2 or not module.imports:
            start, end, line = _plan_line(module, f"from {reader.LIBRARY} import *")
            return text[:start] + line + text[end:]
        for one in needed:
            edit, _ = plan_import(_read(text), reader.LIBRARY, one, one, lambda name: False)
            if edit:
                text = text[:edit[0]] + edit[2] + text[edit[1]:]
    return text


def remove_function(text, name):
    """Take a function out of a file, together with the empty lines after it."""
    function = _read(text).functions.get(name)
    if not function:
        raise CannotEdit(f"There is no function `{name}` in this file.")
    before, after = text[:function.start], text[function.end:]
    rest = after.lstrip("\r\n")
    if after == rest and rest:  # Something else follows on the same line.
        return before + rest
    if rest.strip() or not before.strip():
        return before + rest
    return before.rstrip() + ("\r\n" if "\r\n" in text else "\n")


def _read(text):
    try:
        return reader.read(text)
    except reader.Refused as problem:
        raise CannotEdit(f"Line {problem.line}: {problem.why}") from None


def _plan_line(module, line):
    """Where a new import goes: behind the others, or else behind the docstring."""
    text, newline = module.text, "\r\n" if "\r\n" in module.text else "\n"
    if module.last_import:
        place = module.last_import[1]
        return place, place, newline + line
    first = module.tree.body[0] if module.tree.body else None
    if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant) and isinstance(first.value.value, str):
        place = module.lines.span(first)[1]
        return place, place, newline + line
    place = 0
    while text.startswith("#", place):  # A #! line and the like stay on top.
        end = text.find("\n", place)
        place = len(text) if end < 0 else end + 1
    return place, place, line + newline * (3 if text[place:].strip() else 1)


def plan_import(module, source, name, wish, is_taken):
    """The edit that imports a name, or None if it is here already, and what it is called then."""
    for local, known in module.imports.items():
        if (known.module, known.name) == (source, name):
            return None, local
    local, number = wish, 2
    while is_taken(local) and not (source == reader.LIBRARY and local == name and local not in module.functions):
        local, number = f"{wish}_{number}", number + 1
    said = name if local == name else f"{name} as {local}"
    for known in module.imports.values():
        line = module.text[known.start:known.end]
        if known.module == source and known.name and "\n" not in line and not line.endswith(")"):
            return (known.end, known.end, f", {said}"), local
    return _plan_line(module, f"from {source} import {said}"), local


# Where nodes were put ------------------------------------------------------------------------


_PINS = re.compile(r"^# canvas (\w+): (.*?)[ \t]*$", re.MULTILINE)
_PIN = re.compile(r'("(?:[^"\\]|\\.)*"|[^\s;"]+) (-?\d+),(-?\d+)')


def find_pins_start(text):
    """Where the comments about the canvas begin, which are the last lines of a file."""
    lines = text.splitlines(keepends=True)
    place = len(text)
    while lines and (not lines[-1].strip() or _PINS.match(lines[-1])):
        place -= len(lines.pop())
    kept = text[place:]
    return place + len(kept) - len(kept.lstrip()) if kept.strip() else len(text)


def read_pins(text):
    """{graph: {id of a node: (x, y)}} from the comments `# canvas process: loud 220,40`."""
    return {match[1]: {json.loads(id) if id.startswith('"') else id: (int(x), int(y))
                       for id, x, y in _PIN.findall(match[2])} for match in _PINS.finditer(text)}


def write_pins(text, graph, places):
    """The same text with these places for one graph. Without any, its comment goes."""
    newline = "\r\n" if "\r\n" in text else "\n"
    names = {id: id if re.fullmatch(r"[\w#.]+", id) else json.dumps(id, ensure_ascii=False) for id in places}
    said = "; ".join(f"{names[id]} {round(x)},{round(y)}" for id, (x, y) in places.items())
    line = f"# canvas {graph}: {said}"
    for match in _PINS.finditer(text):
        if match[1] == graph:
            end = match.end()
            if places:
                return text[:match.start()] + line + text[end:]
            rest = text[end:]
            rest = rest[len(rest) - len(rest.lstrip("\r\n")):] if rest.strip() else ""
            before = text[:match.start()]
            return before + rest if rest else before.rstrip() + newline
    if not places:
        return text
    is_first = not _PINS.search(text)
    return text.rstrip() + newline * (3 if is_first else 1) + line + newline
