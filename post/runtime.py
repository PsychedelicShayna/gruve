"""Run independent bindings concurrently and keep effects pending until the take succeeds."""
from __future__ import annotations

import asyncio
from dataclasses import dataclass, replace
import inspect
import os
from pathlib import Path
import sys
from time import monotonic
import traceback

from .concurrent import deferred_work
from .diagram import Graph
from .endpoints import PostError
from ..shape.filters.stages import ENTRY
from . import signature
from .transcript import Carried, NodeError, Transcript, carry, named, own, payload, plain, shown


@dataclass(frozen=True)
class Outcome:
    values: tuple[Transcript, ...]
    pastes: tuple[dict, ...]  # {"text", "method"} in order. An empty method is the one chosen for dictation.
    events: tuple[dict, ...]

    @property
    def delivery(self) -> str | None:
        return "\n".join(item["text"] for item in self.pastes) if self.pastes else None


def drawn(function):
    """Whether this was made with the nodes. Only a file that imports them has loaded them."""
    build = sys.modules.get("gruve.nodes.build")
    return build is not None and isinstance(function, build.Flow)


def brief(value):
    """A shown value for the editor, with long text and long lists cut."""
    if isinstance(value, str):
        return value if len(value) <= 4000 else value[:4000] + "…"
    if isinstance(value, dict):
        return {key: brief(item) for key, item in list(value.items())[:50]}
    if isinstance(value, list):
        return [brief(item) for item in value[:50]] + ["…"] * (len(value) > 50)
    return value


def inside(root: Path, file: Path) -> Path:
    target = file.resolve(strict=True)
    if target.suffix != ".py" or not target.is_relative_to(root) or not target.is_file():
        raise ValueError("Choose a Python file in the post-processor folder.")
    return target


class Runtime:
    """One recording or scratch run. Modules, timings and values expire together."""
    def __init__(self, root, *, trace=False, observe=None):
        self.root = Path(root).resolve(strict=True)
        self.trace, self.observe = trace, observe
        self.modules = {}
        self.signatures = {}
        self.drafts = {}
        self.events = []
        self.delivery = None
        self.started = monotonic()
        self.calls = 0

    def event(self, name, state, value=None, **fields):
        if not self.trace and not self.observe:
            return
        data = dict(name=name, state=state, ms=round((monotonic() - self.started)*1000), **fields)
        if value is not None:
            data.update(text=value.text, data=plain(value.data), ports=value.ports,
                        inputs=tuple(v.origin for v in value.inputs))
        if self.observe:
            self.observe(data)
        if self.trace:
            self.events.append(data)

    def load(self, path):
        path = self.address(path)
        if path not in self.modules:
            namespace = {"__file__": str(path), "__name__": "gruve_post_processor"}
            source = self.drafts[path] if path in self.drafts else path.read_bytes()
            if (b"gruve.nodes" if isinstance(source, bytes) else "gruve.nodes") in source:
                from ..nodes import mine
                mine.use(self.root.parent / "nodes")  # Before the file imports one of them.
            exec(compile(source, str(path), "exec", dont_inherit=True), namespace)
            function = namespace.get("process")
            if not callable(function):
                raise NodeError(f"{path.name} needs a function: def process(said: Transcript) -> Transcript:")
            if not isinstance(function, Graph) and not drawn(function) and (problem := getattr(self.signature(path), "problem", "")):
                raise NodeError(f"{path.name}: {problem}")
            self.modules[path] = function
        return self.modules[path]

    def signature(self, path):
        """The inputs and outputs a node file declares, read from its text. None for a graph."""
        if path not in self.signatures:
            source = self.drafts[path] if path in self.drafts else path.read_bytes()
            self.signatures[path] = signature.read(source if isinstance(source, str) else source.decode("utf-8", "replace"))
        return self.signatures[path]

    def address(self, path):
        # A new graph can be tested at its eventual path without publishing a
        # temporary executable or changing what the recorder can select.
        path = Path(os.path.abspath(path))
        if path in self.drafts:
            from .files import checked
            if path.suffix != ".py":
                raise ValueError("Choose a Python file.")
            return checked(self.root, path, exists=False)
        return inside(self.root, path)

    def hand(self, item, wanted=""):
        """What a node receives for one arrival: the value, fitted to the type its parameter names.

        A Transcript goes into a `str` parameter as its words. Text goes into a `Transcript`
        parameter as a new Transcript. Anything else arrives as it was returned.
        """
        want, value = signature.members(wanted), payload(item)
        if isinstance(value, Transcript):
            return value.text or "" if "str" in want and "Transcript" not in want else value
        if isinstance(value, str) and "Transcript" in want and "str" not in want:
            return Transcript(value, origin=item.origin, inputs=item.inputs)
        return own(value)

    async def invoke(self, file, value, name, stack=(), arguments=None, joined=()):
        """Call one node. `arguments` is one arrival per parameter, for a node with several.

        `joined` is every arrival of a when="all" node, for a parameter written as a list.
        """
        path = self.address(file)
        if path in stack or len(stack) >= 32:
            raise ValueError(f"Recursive post-processor at {path.name}.")
        function = self.load(path)
        if drawn(function):
            raise NodeError(f"{path.parent.name} was made with the new nodes. An earlier graph cannot call it.")
        if isinstance(function, Graph):
            if path.name != ENTRY:
                raise ValueError(f"{path.name} is a graph. A node can call another graph only as its folder’s {ENTRY}.")
            return await self._flow(function, value, name + "/", (*stack, path))
        declared = self.signature(path)
        takes = declared.takes if declared is not None else ()
        if arguments is not None:
            given = [None if item is None else self.hand(item, kind) for item, kind in zip(arguments, (*takes, *[""] * len(arguments)))]
        elif joined and takes and signature.members(takes[0]) & signature.LISTS:
            given = [[self.hand(item, signature.inner(takes[0])) for item in joined]]
        else:
            given = [self.hand(value, takes[0] if takes else "")]
        if inspect.isasyncgenfunction(function):
            result, several = [item async for item in function(*given)], True
        elif inspect.iscoroutinefunction(function):
            result, several = await function(*given), False
        else:
            def call():
                made = function(*given)
                return (list(made), True) if inspect.isgenerator(made) else (made, False)
            result, several = await asyncio.to_thread(call)
            if inspect.isawaitable(result):
                result = await result
        if declared is not None and not declared.problem and declared.several and not several:
            # Declared as an Iterator, and it returned a list or another iterable instead of yielding.
            if result is not None and not isinstance(result, (str, bytes, Transcript)) and hasattr(result, "__iter__"):
                result, several = list(result), True
        sent = []
        for one in (result if several else (result,)):
            self.verify(path, declared, one)
            if one is not None:
                sent.append(carry(one))
        return tuple(sent)

    CHECKED = {"str", "bool", "int", "float", "bytes", "dict", "list", "tuple", "set", "Transcript"}

    def verify(self, path, declared, result):
        """What a node returns has to be what its first line says, because that is what is drawn."""
        if declared is None or declared.problem or result is None:
            return
        if declared.terminal:
            raise NodeError(f"{path.name}: process is declared -> None but returned a value. "
                            f"Write -> {type(result).__name__} to let it flow on.")
        want = signature.members(declared.returns)
        if not want or not want <= self.CHECKED:
            return  # A class of her own, a Protocol, an alias. Only plain names are compared.
        have = {kind.__name__ for kind in type(result).__mro__} | ({"float"} if type(result) is int else set())
        if not have & want:
            got = type(result).__name__
            hint = "Return its .text." if "str" in want and isinstance(getattr(result, "text", None), str) else \
                f"Return that, or write -> {got}."
            raise NodeError(f"{path.name}: process is declared -> {declared.returns} but returned {got}. {hint}")

    async def evaluate(self, entry, value: Transcript, *, release=None) -> Outcome:
        async with deferred_work() as jobs:
            outcome = await self._evaluate(entry, value)
            if jobs and release is not None:
                release(outcome)
        return outcome

    async def _draw(self, flow, path, value: Transcript) -> Outcome:
        """Run a graph made with the nodes. Its pastes count only when the whole graph has finished."""
        from ..nodes import run as engine

        def observe(event):
            if "value" in event:
                event = {**event, "value": brief(shown(event["value"]))}
            if self.observe:
                self.observe(event)
            if self.trace:
                self.events.append(event)

        # A trial of a graph that was never saved has no folder. The worker then starts in an empty one.
        folder = path.parent if path.parent.is_dir() else Path.cwd()
        host = engine.Host(folder=folder, observe=observe if self.trace or self.observe else None)
        engine.host.set(host)
        first = next((item.name for item in flow.graph.params if not item.setting), None)
        made = await engine.start(flow, {first: value.text} if first else {})
        values = tuple(replace(carry(item), origin=name) for name, item in made.items() if item is not None)
        return Outcome(values, tuple(dict(text=item.text, method=item.method) for item in host.pastes), tuple(self.events))

    async def _evaluate(self, entry, value: Transcript) -> Outcome:
        if isinstance(entry, Graph):
            result = await self._flow(entry, value, "", (entry.path,))
        else:
            path = self.address(Path(entry))
            function = self.load(path)
            if drawn(function):
                return await self._draw(function, path, value)
            if isinstance(function, Graph):
                result = await self._flow(function, value, "", (path,))
            else:
                label = path.stem
                self.event(label, "running")
                result = await self.invoke(path, value, label)
                result = tuple(replace(item, origin=label, inputs=(value,)) for item in result)
                for item in result:
                    self.event(label, "value", item)
                self.event(label, "done")
        pastes = () if self.delivery is None else (dict(text=self.delivery, method=""),)
        return Outcome(result, pastes, tuple(self.events))

    def check_types(self, box, boxes, declared):
        """Compare what each wire sends with what the node at its end takes. Nothing has run yet."""
        taken = declared.get(box.name)
        if box.kind == "node" and (taken is None or taken.problem):
            return
        for index, wire in enumerate(box.wires):
            sender = boxes[wire.name]
            source = declared.get(wire.name)
            if sender.kind in ("source", "paste"):
                sent = "Transcript" if sender.kind == "source" else ""
            elif source is None or source.problem:
                continue
            else:
                sent = source.type_of(wire.port)
            what = f'{wire.name}["{wire.port}"]' if wire.port else wire.name
            if box.kind == "paste":
                if not signature.fits(sent, "str | Transcript"):
                    raise NodeError(f"{box.name} pastes text, but {what} sends {sent}. Return str from "
                                    f"{sender.path or wire.name}, or put a node between them that makes text of it.")
                continue
            several = len(taken.inputs) > 1
            parameter, wanted = (taken.inputs[index], taken.takes[index]) if several else (taken.inputs[0], taken.takes[0])
            if box.when == "all" and not several:
                if signature.members(wanted) & signature.LISTS:
                    wanted = signature.inner(wanted)
                elif wanted and "Transcript" not in signature.members(wanted) and not signature.members(wanted) & signature.ANYTHING:
                    raise NodeError(f'{box.name} runs when="all", so {box.path} receives every arrival at once. Write '
                                    f"{parameter}: list[{sent or 'str'}], or {parameter}: Transcript to read them from "
                                    f"{parameter}.inputs.")
                else:
                    continue
            if not signature.fits(sent, wanted):
                raise NodeError(f"{box.name}: {what} sends {sent}, but {box.path} takes {parameter}: {wanted}. "
                                "Change one of the two types, or put a node between them.")

    async def _flow(self, program, value, prefix, stack):
        diagram = program.diagram.validate(runnable=True)
        live = diagram.needed()
        boxes = {b.name: b for b in diagram.boxes if b.name in live}
        outputs = {name: [] for name in diagram.returns}
        inbox = {name: asyncio.Queue() for name in boxes}
        users = {name: set() for name in boxes}
        for box in boxes.values():
            for wire in box.wires:
                users[wire.name].add(box.name)
        workers = {}
        end = object()
        failed = set()
        folder = program.path.parent
        declared = {}
        for box in boxes.values():
            if box.kind == "node":
                try:
                    declared[box.name] = self.signature(self.address(folder / box.path))
                except (OSError, ValueError):
                    declared[box.name] = None  # Loading it reports the problem where it is used.
        for box in boxes.values():
            for wire in box.wires:
                source = declared.get(wire.name)
                if wire.port and source is not None and not source.problem and wire.port not in source.named:
                    has = (f"Its outputs are {', '.join(source.named)}." if source.named else
                           "It has one plain output. Remove the name from the wire." if source.outputs else
                           "It returns None, so nothing leaves it.")
                    raise NodeError(f'{box.name} takes {wire.name}["{wire.port}"], but {boxes[wire.name].path} has no '
                                    f'output named "{wire.port}". {has}')
                if source is not None and source.terminal:
                    raise NodeError(f"{box.name} takes {wire.name}, but {boxes[wire.name].path} returns None, so nothing "
                                    f"leaves it. Remove that wire, or change what {boxes[wire.name].path} returns.")
            taken = declared.get(box.name)
            if taken is not None and len(taken.inputs) > 1 and len(taken.inputs) != len(box.wires):
                raise NodeError(f"{box.name}: {box.path} has {len(taken.inputs)} parameters ({', '.join(taken.inputs)}) "
                                f"and {len(box.wires)} wire{'s' * (len(box.wires) != 1)}. Connect one wire for each "
                                "parameter, in that order.")
            self.check_types(box, boxes, declared)

        def broadcast(key, item):
            if item is not end:
                self.event(prefix + key, "value", item)
                if key in outputs:
                    outputs[key].append(item)
            for target in sorted(users[key]):
                for index, wire in enumerate(boxes[target].wires):
                    if wire.name != key:
                        continue
                    if item is end or not wire.port:
                        inbox[target].put_nowait((index, item))
                    elif isinstance(payload(item), Transcript):
                        if wire.port in item.ports:
                            inbox[target].put_nowait((index, item))
                    elif (piece := named(item.value).get(wire.port)) is not None:
                        # One field of what the node returned, with the same history.
                        inbox[target].put_nowait((index, replace(carry(piece), ports=(), origin=item.origin, inputs=item.inputs)))

        def detach(box):
            # A loser can still serve a different branch or be a requested output.
            for source in {w.name for w in box.wires}:
                if box.name not in users[source]:
                    continue
                users[source].remove(box.name)
                if not users[source] and source not in outputs and not workers[source].done():
                    workers[source].cancel()
                    detach(boxes[source])

        def parameters(box):
            taken = declared.get(box.name)
            return taken.inputs if taken is not None and len(taken.inputs) > 1 else ()

        async def apply(box, incoming, arguments=None):
            name = prefix + box.name
            self.calls += 1
            if self.calls > 4096:
                raise ValueError("More than 4096 calls in one take. Check branches returning many values.")
            self.event(name, "running", sources=tuple(item.origin for item in incoming))
            started = monotonic()
            received = Transcript(inputs=incoming) if box.when == "all" or arguments else incoming[0]
            try:
                if box.kind == "paste":
                    if received.text is None:
                        raise ValueError("Paste needs text. Join the inputs in a Python function first.")
                    if self.delivery is not None:
                        raise ValueError("More than one paste requested. Select First or combine the results.")
                    self.delivery = received.text
                    emitted = (received,)
                else:
                    emitted = await self.invoke(program.path.parent / box.path, received, name, stack, arguments,
                                                incoming if box.when == "all" and not arguments else ())
            except asyncio.CancelledError:
                self.event(name, "withdrawn")
                raise
            except Exception:
                self.event(name, "error")
                # An ordinary function used exclusively as a candidate may lose
                # to a usable answer. Never hide a shared error or a graph's
                # failure after it requested a paste.
                if (box.kind == "node" and box.name not in outputs and users[box.name]
                        and all(boxes[key].when == "race" for key in users[box.name])):
                    function = self.modules.get((program.path.parent / box.path).resolve())
                    if function is not None and not isinstance(function, Graph):
                        failed.add(box.name)
                        return
                raise
            if len(emitted) > 4096:
                raise ValueError(f"{name} emitted too many values.")
            for v in emitted:
                # Preserve a nested graph's internal provenance without treating two uses
                # of the same external file as the same node.
                parents = (v,) if v.origin.startswith(name + "/") else incoming
                broadcast(box.name, replace(v, origin=name, inputs=parents))
            self.event(name, "finished", count=len(emitted), duration=round((monotonic() - started)*1000))

        async def collect(box):
            if box.kind == "source":
                broadcast(box.name, replace(value, origin=prefix + box.name,
                                             inputs=(value,) if value.origin else value.inputs))
                return
            pending = len(box.wires)
            gathered = [[] for _ in box.wires]
            rejected = False
            named = parameters(box)
            async with asyncio.TaskGroup() as group:
                while pending:
                    index, item = await inbox[box.name].get()
                    if item is end:
                        pending -= 1
                    elif named:
                        gathered[index].append(item)
                    elif box.when in ("first", "race"):
                        if box.when == "race" and not (item.text or "").strip():
                            rejected = True
                            continue
                        detach(box)
                        await apply(box, (item,))
                        return
                    elif box.when == "all":
                        gathered[index].append(item)
                    elif box.when == "serial":
                        await apply(box, (item,))
                    else:
                        group.create_task(apply(box, (item,)))
                if box.when == "race" and (rejected or any(w.name in failed for w in box.wires)):
                    raise ValueError(f"{box.name} received no usable text.")
                if named and any(gathered):
                    # One argument per parameter: what its wire delivered, or None when nothing came.
                    for parameter, arrivals in zip(named, gathered):
                        if len(arrivals) > 1:
                            raise NodeError(
                                f"{box.name}: {len(arrivals)} values arrived for the parameter {parameter}, and a "
                                'parameter takes one. Give process one parameter and when="all" to receive every '
                                "arrival in said.inputs.")
                    arguments = tuple(arrivals[0] if arrivals else None for arrivals in gathered)
                    await apply(box, tuple(a for a in arguments if a is not None), arguments)
                elif box.when == "all" and any(gathered):
                    await apply(box, tuple(item for group_items in gathered for item in group_items))

        async def worker(box):
            await collect(box)
            self.event(prefix + box.name, "done")
            broadcast(box.name, end)

        async with asyncio.TaskGroup() as group:
            for box in boxes.values():
                workers[box.name] = group.create_task(worker(box))
        return tuple(item for branch in outputs.values() for item in branch)


def cause(error):
    """The first thing that went wrong. Nodes run side by side, so a graph wraps its failures in groups."""
    while isinstance(error, BaseExceptionGroup):
        error = error.exceptions[0]
    return error


def place(error, folder):
    """Where in this folder it went wrong, as (file name, line), or None when it was not in there."""
    for frame in reversed(traceback.extract_tb(error.__traceback__)):
        path = Path(frame.filename)
        if path.is_relative_to(folder):
            return path.name, frame.lineno
    return None


def one_line(error, folder):
    """A failure for a terminal. Mistakes that the library explains need no line number, other ones do."""
    problem = getattr(sys.modules.get("gruve.nodes.spec"), "NodeProblem", NodeError)
    said = " ".join(str(error).split())
    text = f"{type(error).__name__}: {said}" if said else type(error).__name__
    at = None if isinstance(error, (PostError, NodeError, problem)) else place(error, folder)
    return f"{at[0]}, line {at[1]}: {text}" if at else text


def run(process):
    """Try a file in a terminal, or run it as one step: echo "some words" | python clean.py.

    The words come from stdin and the result goes to stdout. Nothing is pasted. A failure is one
    line on stderr and exit status 1, so a caller can tell it from an answer.
    """
    import json
    import sys
    text = sys.stdin.read()
    if not text.strip():
        raise SystemExit("No words on stdin.")
    if isinstance(process, Graph):
        wanted = ()
    else:
        wanted = signature.members(next(iter(signature.read(Path(process.__code__.co_filename).read_text(encoding="utf-8")).takes), ""))
    said = text if "str" in wanted and "Transcript" not in wanted else Transcript(text)

    async def finish(awaitable):
        async with deferred_work():
            return await awaitable

    try:
        result = process(said)
        if inspect.isawaitable(result):
            result = asyncio.run(finish(result))
        if inspect.isgenerator(result):
            result = list(result)
    except (Exception, BaseExceptionGroup) as error:
        error = cause(error)
        if not isinstance(error, Exception):  # Ctrl+C is no failure of the file.
            raise error from None
        home = process.path if isinstance(process, Graph) or drawn(process) else process.__code__.co_filename
        raise SystemExit(one_line(error, Path(home).resolve().parent)) from None
    lines = []
    for item in (result if isinstance(result, (list, tuple)) else () if result is None else (result,)):
        item = carry(item)
        lines.append(item.text if item.text is not None else json.dumps(plain(item.data), ensure_ascii=False))
    if lines:
        # A pipe gets exactly the text. A terminal also gets a line end.
        print("\n".join(lines), end="\n" if sys.stdout.isatty() else "")
