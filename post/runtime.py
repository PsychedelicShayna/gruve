"""Run independent bindings concurrently and keep effects pending until the take succeeds."""
from __future__ import annotations

import asyncio
from dataclasses import dataclass, replace
import inspect
import os
from pathlib import Path
from time import monotonic

from .concurrent import deferred_work
from .diagram import Graph
from ..shape.filters.stages import ENTRY
from . import signature
from .transcript import NodeError, Outputs, Transcript, plain, values


@dataclass(frozen=True)
class Outcome:
    values: tuple[Transcript, ...]
    delivery: str | None
    events: tuple[dict, ...]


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
            exec(compile(source, str(path), "exec", dont_inherit=True), namespace)
            function = namespace.get("process")
            if function is None and callable(transform := namespace.get("transform")):
                # Existing GRUVE text functions can participate without a second interpreter.
                def function(value):
                    return value.with_text(transform(value.text))
            if not callable(function):
                raise NodeError(f"{path.name} needs a function: def process(said: Transcript) -> Transcript:")
            if not isinstance(function, Graph) and (problem := getattr(self.signature(path), "problem", "")):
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

    async def invoke(self, file, value, name, stack=(), arguments=None):
        """Call one node. `arguments` is one value per parameter, for a node with several."""
        path = self.address(file)
        if path in stack or len(stack) >= 32:
            raise ValueError(f"Recursive post-processor at {path.name}.")
        function = self.load(path)
        if isinstance(function, Graph):
            if path.name != ENTRY:
                raise ValueError(f"{path.name} is a graph. A node can call another graph only as its folder’s {ENTRY}.")
            return await self._flow(function, value, name + "/", (*stack, path))
        arguments = (value,) if arguments is None else arguments
        if inspect.iscoroutinefunction(function):
            result = await function(*arguments)
        else:
            result = await asyncio.to_thread(function, *arguments)
            if inspect.isawaitable(result):
                result = await result
        declared = self.signature(path)
        if declared is not None and not declared.problem:
            # What a node returns has to be what its first line says, because that is what is drawn.
            if declared.terminal and result is not None:
                raise NodeError(f"{path.name}: process is declared -> None but returned a value. "
                                "Write -> Transcript to let it flow on.")
            if declared.named and result is not None and not isinstance(result, Outputs):
                raise NodeError(f"{path.name}: process is declared with named outputs ({', '.join(declared.named)}). "
                                "Return an instance of that class, with the transcript in one of its fields.")
            if not declared.named and isinstance(result, Outputs):
                raise NodeError(f"{path.name}: process returned {type(result).__name__} but its return type "
                                f"does not say so. Write -> {type(result).__name__}.")
        return values(result)

    async def evaluate(self, entry, value: Transcript, *, release=None) -> Outcome:
        async with deferred_work() as jobs:
            outcome = await self._evaluate(entry, value)
            if jobs and release is not None:
                release(outcome)
        return outcome

    async def _evaluate(self, entry, value: Transcript) -> Outcome:
        if isinstance(entry, Graph):
            result = await self._flow(entry, value, "", (entry.path,))
        else:
            path = self.address(Path(entry))
            function = self.load(path)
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
        return Outcome(result, self.delivery, tuple(self.events))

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
            taken = declared.get(box.name)
            if taken is not None and len(taken.inputs) > 1 and len(taken.inputs) != len(box.wires):
                raise NodeError(f"{box.name}: {box.path} has {len(taken.inputs)} parameters ({', '.join(taken.inputs)}) "
                                f"and {len(box.wires)} wire{'s' * (len(box.wires) != 1)}. Connect one wire for each "
                                "parameter, in that order.")

        def broadcast(key, item):
            if item is not end:
                self.event(prefix + key, "value", item)
                if key in outputs:
                    outputs[key].append(item)
            for target in sorted(users[key]):
                for index, wire in enumerate(boxes[target].wires):
                    if wire.name == key and (item is end or not wire.port or wire.port in item.ports):
                        inbox[target].put_nowait((index, item))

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
                    emitted = await self.invoke(program.path.parent / box.path, received, name, stack, arguments)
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


def run(process):
    """Run a file with text on stdin. A terminal prints results and never injects keys."""
    import json
    import sys
    value = Transcript(sys.stdin.read())
    result = process(value)
    if inspect.isawaitable(result):
        async def finish(awaitable):
            async with deferred_work():
                return await awaitable
        result = asyncio.run(finish(result))
    for item in values(result):
        print(item.text if item.text is not None else json.dumps(plain(item.data), ensure_ascii=False))
