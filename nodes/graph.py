"""A graph: nodes, what is set on them, and the wires between them. Every change makes a new graph.

The input node and the return node are in the graph as well, so they are drawn, moved and wired like
the others. In the code they are the first line of the function and its `return`.
"""
from __future__ import annotations

from dataclasses import dataclass, field, replace
from functools import cached_property
import keyword

from . import types
from .spec import INPUT, MISSING, Field, NodeProblem, Port, Spec, humane

INTO, BACK = "input", "return"  # The names of the two nodes that stand for the function itself.


@dataclass(frozen=True)
class Link:
    """One output of one node."""
    box: str
    port: str


@dataclass(frozen=True)
class Param:
    """One thing the graph is given. A setting becomes a property of the node, and has a value."""
    name: str
    type: str = "str"
    default: object = MISSING
    setting: bool = False


@dataclass(frozen=True)
class Result:
    name: str
    link: Link | None = None


@dataclass(frozen=True)
class Box:
    name: str
    type: str
    wires: tuple[Link | None, ...] = ()
    values: dict = field(default_factory=dict)   # Properties with a value of their own.
    dynamic: dict = field(default_factory=dict)  # Properties set to input, with the wire that goes in.
    keep: tuple[str, ...] = ()                   # Inputs that are passed on as outputs.

    def __hash__(self):
        return hash((self.name, self.type))


@dataclass(frozen=True)
class Socket:
    """One input of a box as the canvas draws it: a wire can go in here."""
    key: str
    label: str
    type: str
    link: Link | None
    optional: bool = False
    property: bool = False
    help: str = ""


@dataclass(frozen=True)
class Out:
    key: str
    type: str
    kept: str = ""  # The input it passes on.


@dataclass(frozen=True)
class Graph:
    name: str = "process"
    doc: str = ""
    params: tuple[Param, ...] = (Param("transcript"),)
    boxes: tuple[Box, ...] = ()
    results: tuple[Result, ...] | None = None  # None while there is no return node.

    @cached_property
    def names(self):
        return {box.name: box for box in self.boxes}

    def __hash__(self):
        return hash((self.name, self.boxes))

    # Reading ---------------------------------------------------------------------------------

    def sockets(self, name, specs) -> tuple[Socket, ...]:
        if name == INTO:
            return ()
        if name == BACK:
            return tuple(Socket(item.name, item.name, "Any", item.link) for item in self.results or ())
        box = self.names[name]
        spec = specs[box.type]
        found = []
        for index, port in enumerate(spec.inputs):
            found.append(Socket(port.name, port.name, port.type, box.wires[index] if index < len(box.wires) else None, port.optional,
                                help=port.help))
        if spec.several:
            for index, link in enumerate(box.wires[len(spec.inputs):]):
                key = f"{spec.several.name}_{index + 1}"
                found.append(Socket(key, key, spec.several.type, link, help=spec.several.help))
        for item in spec.fields:
            if item.name in box.dynamic:
                found.append(Socket(item.name, item.name, item.socket, box.dynamic[item.name], property=True, help=item.help))
        return tuple(found)

    def outputs(self, name, specs) -> tuple[Out, ...]:
        """The outputs with their types as declared. `Typing` says what they carry in this graph."""
        if name == INTO:
            return tuple(Out(item.name, item.type) for item in self.params)
        if name == BACK:
            return ()
        box = self.names[name]
        spec = specs[box.type]
        found = [Out(port.name, self._declared(box, spec, port)) for port in spec.outputs]
        taken = {out.key for out in found}
        kinds = {item.key: item.type for item in self.sockets(name, specs)}
        for key in box.keep:
            if key in kinds:
                found.append(Out(passed(key, taken), kinds[key], key))
        return tuple(found)

    @staticmethod
    def _declared(box, spec, port):
        if not port.type.startswith("="):
            return port.type
        name = port.type[1:]
        if name in box.dynamic:
            return "Any"
        item = spec.field(name)
        value = box.values.get(name, item.default if item else "Any")
        return "Any" if value is MISSING or value is None else str(value)

    def links(self, name=None):
        """Every wire as (link, box it goes to, socket key). The socket of an input is its position."""
        for box in self.boxes:
            for index, link in enumerate(box.wires):
                if link:
                    yield link, box.name, index
            for key, link in box.dynamic.items():
                if link:
                    yield link, box.name, key
        for item in self.results or ():
            if item.link:
                yield item.link, BACK, item.name

    def before(self, name) -> set[str]:
        """Every box whose output reaches this one."""
        feeds = {}
        for link, target, _ in self.links():
            feeds.setdefault(target, set()).add(link.box)
        found, pending = set(), [name]
        while pending:
            for source in feeds.get(pending.pop(), ()):
                if source not in found:
                    found.add(source)
                    pending.append(source)
        return found

    def ordered(self) -> tuple[Box, ...]:
        """Boxes so that each comes after what it needs, and otherwise in the order they were made."""
        needs = {box.name: {link.box for link in (*box.wires, *box.dynamic.values()) if link} - {INTO} for box in self.boxes}
        done, result, waiting = set(), [], list(self.boxes)
        while waiting:
            ready = next((box for box in waiting if needs[box.name] <= done), None)
            if ready is None:
                raise NodeProblem("A wire goes round in a circle: " + ", ".join(box.name for box in waiting) + ".")
            waiting.remove(ready)
            done.add(ready.name)
            result.append(ready)
        return tuple(result)

    # Changing --------------------------------------------------------------------------------

    def with_box(self, box):
        return replace(self, boxes=tuple(box if old.name == box.name else old for old in self.boxes))

    def free(self, base, taken=()):
        """A name nobody has: `reply`, then `reply_2`."""
        used = {INTO, BACK, *self.names, *(item.name for item in self.params), *taken}
        name, index = base, 2
        while name in used:
            name, index = f"{base}_{index}", index + 1
        return name

    def kinds(self, specs) -> set[str]:
        """Every kind of node this graph needs: its boxes, and the nodes that a property names."""
        named = {box.values[item.name] for box in self.boxes if box.type in specs for item in specs[box.type].fields
                 if item.kind == "node" and isinstance(box.values.get(item.name), str)}
        return {box.type for box in self.boxes} | named

    def change(self, name, kind):
        """Another kind of node in the same place. Both need the same sockets, as a node and its copy have."""
        return self.with_box(replace(self.names[name], type=kind))

    def add(self, spec: Spec, *, values=None, name=None):
        """Put a node on the canvas. Returns the graph and the name of the new box."""
        name = self.free(name or spec.noun)
        wires = (None,) * (len(spec.inputs) + (spec.count if spec.several else 0))
        return replace(self, boxes=(*self.boxes, Box(name, spec.id, wires, dict(values or {})))), name

    def remove(self, *names):
        gone = set(names)
        cut = lambda link: None if link and link.box in gone else link
        boxes = tuple(replace(box, wires=tuple(map(cut, box.wires)), dynamic={k: cut(v) for k, v in box.dynamic.items()})
                      for box in self.boxes if box.name not in gone)
        results = None if BACK in gone or self.results is None else tuple(replace(r, link=cut(r.link)) for r in self.results)
        return replace(self, boxes=boxes, results=results)

    def connect(self, link: Link | None, target: str, key: str, specs):
        """Put a wire into a socket, or take it out with None. What was in the socket is replaced."""
        if link is not None:
            if link.port not in {out.key for out in self.outputs(link.box, specs)}:
                raise NodeProblem(f"{link.box} has no output named {link.port}.")
            if link.box == target or target in self.before(link.box):
                raise NodeProblem("That wire would feed a node its own result.")
        if target == BACK:
            return replace(self, results=tuple(replace(r, link=link) if r.name == key else r for r in self.results or ()))
        box = self.names[target]
        if key in box.dynamic:
            return self.with_box(replace(box, dynamic={**box.dynamic, key: link}))
        index = self.position(box, specs[box.type], key)
        wires = [*box.wires, *[None] * (index + 1 - len(box.wires))]
        wires[index] = link
        return self.with_box(replace(box, wires=tuple(wires)))

    @staticmethod
    def position(box, spec, key):
        for index, port in enumerate(spec.inputs):
            if port.name == key:
                return index
        if spec.several and key.startswith(spec.several.name + "_") and key.rpartition("_")[2].isdigit():
            return len(spec.inputs) + int(key.rpartition("_")[2]) - 1
        raise NodeProblem(f"{box.name} has no input named {key}.")

    def set(self, name, key, value, specs):
        """Give a property a value of its own. MISSING goes back to the default. INPUT gives it a socket."""
        box = self.names[name]
        values, dynamic = dict(box.values), dict(box.dynamic)
        if value is INPUT:
            values.pop(key, None)  # The code has one place for a property, so a graph remembers one thing.
            dynamic.setdefault(key, None)
            return self.with_box(replace(box, values=values, dynamic=dynamic))
        dynamic.pop(key, None)
        values.pop(key, None)
        if value is not MISSING:
            values[key] = value
        made = self.drop_kept(name, {key}, specs) if key in box.dynamic else self
        return made.with_box(replace(made.names[name], values=values, dynamic=dynamic))

    def drop_kept(self, name, keys, specs):
        """Stop passing inputs on, and take out the wires that came from there. The node's own outputs keep theirs."""
        made = self.without({Link(name, out.key) for out in self.outputs(name, specs) if out.kept in keys})
        box = made.names[name]
        return made.with_box(replace(box, keep=tuple(key for key in box.keep if key not in keys)))

    def moved(self, links):
        """Every wire that starts at one of these outputs starts at the other one instead. None takes it out."""
        move = lambda link: links.get(link, link)
        boxes = tuple(replace(box, wires=tuple(map(move, box.wires)), dynamic={k: move(v) for k, v in box.dynamic.items()})
                      for box in self.boxes)
        return replace(self, boxes=boxes, results=self.results and tuple(replace(r, link=move(r.link)) for r in self.results))

    def without(self, links):
        return self.moved(dict.fromkeys(links))

    def pass_on(self, name, key, on, specs):
        """Return an input as an extra output, or stop. This is the same for every kind of node."""
        box = self.names[name]
        if not on:
            return self.drop_kept(name, {key}, specs)
        order = [socket.key for socket in self.sockets(name, specs)]
        return self.with_box(replace(box, keep=tuple(k for k in order if k in box.keep or k == key)))

    def set_count(self, name, count, specs):
        """How many of the repeated input there are."""
        box, spec = self.names[name], specs[self.names[name].type]
        fixed, count = len(spec.inputs), max(0, min(int(count), 32))
        extra = (*box.wires[fixed:], *[None] * count)[:count]
        wires = (*(*box.wires, *[None] * fixed)[:fixed], *extra)
        gone = {f"{spec.several.name}_{i + 1}" for i in range(count, 40)} & set(box.keep)
        made = self.drop_kept(name, gone, specs)
        return made.with_box(replace(made.names[name], wires=wires))

    def rename(self, old, new, taken=()):
        check_name(new, {*self.names, *(p.name for p in self.params)} - {old}, taken)
        swap = lambda link: Link(new, link.port) if link and link.box == old else link
        boxes = tuple(replace(box, name=new if box.name == old else box.name, wires=tuple(map(swap, box.wires)),
                              dynamic={k: swap(v) for k, v in box.dynamic.items()}) for box in self.boxes)
        return replace(self, boxes=boxes, results=self.results and tuple(replace(r, link=swap(r.link)) for r in self.results))

    def copy(self, names):
        """Duplicate boxes. Wires among them are copied, wires from outside stay connected."""
        made, fresh = self, {}
        for name in names:
            box = self.names.get(name)
            if box:
                base = name.rpartition("_")[0] if name.rpartition("_")[2].isdigit() else name
                fresh[name] = made.free(base)
                made = replace(made, boxes=(*made.boxes, replace(box, name=fresh[name])))
        swap = lambda link: Link(fresh[link.box], link.port) if link and link.box in fresh else link
        for new in fresh.values():
            box = made.names[new]
            made = made.with_box(replace(box, wires=tuple(map(swap, box.wires)), dynamic={k: swap(v) for k, v in box.dynamic.items()}))
        return made, tuple(fresh.values())

    def follow(self, old, new):
        """Keep the wires when a node inside has other sockets now. They are matched by name."""
        boxes = []
        for box in self.boxes:
            was, now = old.get(box.type), new.get(box.type)
            if was is None or now is None or was.inputs == now.inputs and was.fields == now.fields:
                boxes.append(box)
                continue
            names = [now.inputs[n].name if was.lost and n < len(now.inputs) and port.name == f"input_{n + 1}" else port.name
                     for n, port in enumerate(was.inputs)]  # A node that was gone and is back: then only the order is known.
            held = {**dict(zip(names, box.wires)), **box.dynamic}
            fields = {item.name for item in now.fields}
            inputs = [port.name for port in now.inputs]
            boxes.append(replace(
                box, wires=(*(held.get(name) for name in inputs), *box.wires[len(names):]),
                values={k: v for k, v in box.values.items() if k in fields},
                dynamic={k: v for k, v in held.items() if k in fields and (k in box.dynamic or v is not None)},
                keep=tuple(k for k in box.keep if k in fields or k in inputs or k not in held)))
        made = replace(self, boxes=tuple(boxes))
        # The first output of a node that was gone is called `result` until the node is back and says its name.
        back = {Link(b.name, "result"): Link(b.name, new[b.type].outputs[0].name) for b in boxes if b.type in new and new[b.type].outputs
                and b.type in old and old[b.type].lost and not old[b.type].source and not new[b.type].lost}
        made = made.moved(back) if back else made
        there = {Link(name, out.key) for name in (INTO, *(b.name for b in boxes if b.type in new)) for out in made.outputs(name, new)}
        return made.without({link for link, _, _ in made.links() if link not in there})

    def pack(self, names, title, typing):
        """Take these boxes out into a graph of their own. Returns that graph, and where its sockets are wired.

        What came from outside becomes an input, and what is used outside becomes an output. One node cannot
        be both before and after another, so what stands between these boxes has to be one of them.
        """
        inside = {name for name in names if name in self.names}
        needed = set().union(*(self.before(name) for name in inside)) - inside
        if between := [box.name for box in self.boxes if box.name in needed and self.before(box.name) & inside]:
            is_, it = ("stands", "it") if len(between) == 1 else ("stand", "them")
            raise NodeProblem(f"{', '.join(between)} {is_} between these nodes. Select {it} as well, or one side only.")
        params, given, results, used = [], {}, [], {}
        carried = lambda link: typing.carries.get(link, "Any")
        for link, target, _ in self.links():
            if target in inside and link.box not in inside and link not in given:
                name, index = link.port if link.box == INTO or link.port not in ("value", "result", "text") else link.box, 2
                base = name
                while name in {p.name for p in params} | inside:
                    name, index = f"{base}_{index}", index + 1
                given[link] = name
                params.append(Param(name, carried(link)))
            elif link.box in inside and target not in inside and link not in used:
                name, index = link.port, 2
                while name in {r.name for r in results}:
                    name, index = f"{link.port}_{index}", index + 1
                used[link] = name
                results.append(Result(name, link))
        move = lambda link: Link(INTO, given[link]) if link in given else link
        boxes = tuple(replace(self.names[box.name], wires=tuple(map(move, box.wires)), dynamic={k: move(v) for k, v in box.dynamic.items()})
                      for box in self.boxes if box.name in inside)
        return Graph(title, "", tuple(params), boxes, tuple(results) or None), given, used

    def swap(self, names, spec, given, used):
        """Put one box of this kind where the packed boxes were."""
        made, name = self.add(spec)
        wires = {value: link for link, value in given.items()}
        box = replace(made.names[name], wires=tuple(wires.get(port.name) for port in spec.inputs))
        made = made.with_box(box)
        move = lambda link: Link(name, used[link]) if link in used else link
        boxes = tuple(b if b.name in names or b.name == name else replace(
            b, wires=tuple(map(move, b.wires)), dynamic={k: move(v) for k, v in b.dynamic.items()}) for b in made.boxes)
        made = replace(made, boxes=boxes, results=made.results and tuple(replace(r, link=move(r.link)) for r in made.results))
        return made.remove(*names), name

    def set_params(self, params):
        """Change what goes in. Wires follow a rename by position when the number stays the same.

        They are put in the order a function needs: what must be given, what has a value to start with, properties.
        """
        params = tuple(params)
        seen = set()
        for item in params:
            check_name(item.name, seen | set(self.names))
            types.parse(item.type)
            seen.add(item.name)
        made = replace(self, params=tuple(sorted(params, key=lambda p: 2 if p.setting else p.default is not MISSING)))
        if len(params) == len(self.params):
            moves = {Link(INTO, a.name): Link(INTO, b.name) for a, b in zip(self.params, params) if a.name != b.name}
        else:
            moves = {}
        left = {item.name for item in params}
        swap = lambda link: link if not link or link.box != INTO else moves.get(link, link if link.port in left else None)
        boxes = tuple(replace(box, wires=tuple(map(swap, box.wires)), dynamic={k: swap(v) for k, v in box.dynamic.items()})
                      for box in made.boxes)
        return replace(made, boxes=boxes, results=made.results and tuple(replace(r, link=swap(r.link)) for r in made.results))

    def set_results(self, results):
        seen = set()
        for item in results or ():
            check_name(item.name, seen)
            seen.add(item.name)
        return replace(self, results=None if results is None else tuple(results))


def passed(key, taken):
    """The name of an input that is passed on. The node's own output comes first when both have one name."""
    return key if key not in taken else key + "_in"


def check_name(name, used=(), taken=()):
    if not name.isidentifier() or keyword.iskeyword(name) or name.startswith("_"):
        raise NodeProblem(f"{name!r} cannot be a name. Use letters, digits and _, and start with a letter.")
    if name in taken:
        raise NodeProblem(f"{name} is the name of a node type. Choose another.")
    if name in (INTO, BACK, "keep", "node", "nodes", "outputs", "unwired"):
        raise NodeProblem(f"{name} already means something in a graph. Choose another.")
    if name in used:
        raise NodeProblem(f"There is already something named {name}.")


@dataclass
class Typing:
    """What each wire carries in this graph, and what does not fit.

    carries:  {Link: type}, every output with its type here.
    takes:    {(box, socket): type}, every socket with its type here.
    maybe:    {(box, socket)}, wires that can be empty where the node needs a value. It then does not run.
    problems: {(box, socket): sentence}. An empty socket is named "" when it concerns the whole node.
    """
    carries: dict
    takes: dict
    maybe: set
    problems: dict


def resolve(graph: Graph, specs) -> Typing:
    carries, takes, maybe, problems = {}, {}, set(), {}
    for item in graph.params:
        carries[Link(INTO, item.name)] = item.type
    for box in graph.ordered():
        spec = specs.get(box.type)
        if spec is None:
            problems[box.name, ""] = f"There is no node named {box.type}."
            continue
        if spec.lost:
            problems[box.name, ""] = spec.lost
        bound, uncertain = {}, False
        sockets = graph.sockets(box.name, specs)
        for socket in sockets:
            where = (box.name, socket.key)
            takes[where] = socket.type
            if socket.link is None:
                if not socket.optional:
                    problems[where] = (f"{socket.label} is set to input. Connect a wire to it, or give it a value." if socket.property
                                       else f"Connect something to {socket.label}.")
                continue
            sent = carries.get(socket.link)
            if sent is None:
                problems[where] = f"{socket.link.box} no longer has an output named {socket.link.port}."
                continue
            # A socket that may stay empty takes what may be empty.
            wanted = types.maybe(socket.type) if socket.optional else socket.type
            verdict = types.fits(sent, wanted, bound)
            if not verdict:
                problems[where] = f"This wire carries {sent}, and {socket.label} takes {types.show(types.fill(socket.type, bound))}."
            elif verdict is types.Fit.MAYBE or types.parse(socket.type)[0] == "var" and types.optional(sent):
                if verdict is types.Fit.MAYBE:
                    maybe.add(where)
                    uncertain = True
        for socket in sockets:
            takes[box.name, socket.key] = types.show(types.fill(socket.type, bound))
        for item in spec.fields:
            if item.name not in box.dynamic and box.values.get(item.name, item.default) is MISSING:
                problems[box.name, item.name] = f"Set {humane(item.name).lower()} in the properties."
            elif item.kind == "node" and item.name not in box.dynamic:
                name = box.values.get(item.name, item.default)
                named = specs.get(name)
                if named is None or named.lost:
                    problems[box.name, item.name] = named.lost if named else f"There is no node named {name}." if name else \
                        "Choose which node to run."
        for out in graph.outputs(box.name, specs):
            if out.kept:
                link = next((s.link for s in sockets if s.key == out.kept), None)
                kind = carries.get(link, takes[box.name, out.kept]) if link else takes[box.name, out.kept]
                if spec.early and not any(field.name == out.kept for field in spec.fields):
                    kind = types.maybe(kind)  # It may not have arrived yet when this node is done.
            else:
                try:
                    kind = types.show(types.fill(out.type, bound))
                except ValueError as error:
                    problems[box.name, ""], kind = str(error), "Any"
            carries[Link(box.name, out.key)] = types.maybe(kind) if uncertain else kind
    for item in graph.results or ():
        if item.link is None:
            problems[BACK, item.name] = f"Connect something to {item.name}, or remove it."
        elif item.link not in carries:
            problems[BACK, item.name] = f"{item.link.box} no longer has an output named {item.link.port}."
        takes[BACK, item.name] = carries.get(item.link, "Any")
    return Typing(carries, takes, maybe, problems)


def accepts(graph: Graph, link: Link, target: str, key: str, specs) -> tuple[types.Fit, str]:
    """Whether this wire may go in there, and the sentence that says why not."""
    try:
        made = graph.connect(link, target, key, specs)
        typing = resolve(made, specs)
    except NodeProblem as error:
        return types.Fit.NO, str(error)
    if problem := typing.problems.get((target, key)):
        return types.Fit.NO, problem
    # What a node passes along can change with this wire, and then a wire further on may not fit any more.
    before = resolve(graph, specs).problems
    for (box, socket), problem in typing.problems.items():
        if (box, socket) not in before:
            return types.Fit.NO, f"With this wire, {box} no longer works. {problem}"
    return (types.Fit.MAYBE, "") if (target, key) in typing.maybe else (types.Fit.YES, "")


def spec_of(graph: Graph, specs, *, title=None, group="Mine", path=None, source="", run=None, flow=None) -> Spec:
    """The kind of node that a graph makes: its input node is the sockets, its return node the outputs."""
    typing = resolve(graph, specs)
    inputs = tuple(Port(p.name, p.type, p.default is not MISSING or types.optional(p.type)) for p in graph.params if not p.setting)
    fields = []
    for p in graph.params:
        if p.setting:
            plain = {"str": "text", "int": "int", "float": "float", "bool": "bool"}.get(types.certain(p.type), "json")
            fields.append(Field(p.name, p.type, p.default, plain))
    outputs = tuple(Port(item.name, typing.takes.get((BACK, item.name), "Any")) for item in graph.results or ())
    return Spec(graph.name, title or humane(graph.name), group, graph.doc, inputs, None, 1, tuple(fields), outputs, f"{graph.name}_1",
                run, flow, source, path)
