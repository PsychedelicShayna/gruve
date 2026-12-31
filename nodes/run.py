"""Run a graph. Every node starts as soon as what it needs has arrived, so branches run side by side.

None on a wire means that nothing is there. A node that needs that value does not run, and neither does
what comes after it. An input written as `str | None` receives the None. That is the whole rule for a
choice: `when` sends its value on or sends nothing.
"""
from __future__ import annotations

import asyncio
from contextlib import asynccontextmanager, suppress
from contextvars import ContextVar, copy_context
from dataclasses import dataclass, field
from enum import Enum
import fcntl
import inspect
import os
from pathlib import Path
from threading import Thread
from time import monotonic

from . import types
from .graph import BACK, INTO, Link, resolve
from .spec import MISSING, NodeProblem, humane


within: ContextVar[tuple] = ContextVar("within", default=())  # The nodes that the running one is inside of.
doing: ContextVar[str] = ContextVar("doing", default="")  # The same as a path of names, for what is told about the run.
place: ContextVar[tuple] = ContextVar("place", default=())  # Where the running node stands in the graph.


@dataclass
class Paste:
    text: str
    method: str = ""  # The name of an input method. Empty is the one chosen for dictation.
    place: tuple = field(default_factory=place.get)


@dataclass
class Host:
    """What a run may touch outside the graph: its folder, the keyboard and the watching editor."""
    folder: Path = field(default_factory=Path.cwd)
    observe: object = None
    pastes: list[Paste] = field(default_factory=list)
    calls: int = 0
    turn: bool = False  # Whether this run has the folder to itself.
    began: float = field(default_factory=monotonic)

    def unsaid(self, place):
        """Take back what was to be pasted from inside a node that failed or was stopped. Another one may stand in for it."""
        self.pastes[:] = [item for item in self.pastes if item.place[:len(place)] != place]

    def tell(self, name, state, **more):
        if self.observe:
            self.observe(dict(name=name, state=state, ms=round((monotonic() - self.began) * 1000), **more))


host: ContextVar[Host] = ContextVar("host")


def here() -> Host:
    """The run that this node belongs to. Outside a run, the folder is where the program was started."""
    found = host.get(None)
    if found is None:
        found = Host()
        host.set(found)
    return found


class Upstream(Exception):
    """A node before this one failed. That failure is reported, not this one."""


def called(name, graph, specs):
    """How a message names a box: its title, and its own name when it was given one."""
    spec = specs[graph.names[name].type]
    base = spec.noun
    return spec.title if name == base or name.removeprefix(base + "_").isdigit() else f"{name} ({spec.title})"


def problems(flow, path=(), inside=()):
    """Everything that keeps this graph from running, also inside its nodes, as (box, sentence)."""
    typing = resolve(flow.graph, flow.specs)
    for (box, _), sentence in typing.problems.items():
        where = humane(box) if box in (INTO, BACK) else called(box, flow.graph, flow.specs) if box in flow.graph.names and \
            flow.graph.names[box].type in flow.specs else box
        yield " / ".join((*path, where)), sentence
    for kind, spec in flow.specs.items():
        if spec.flow is not None and kind not in inside:
            yield from problems(spec.flow, (*path, spec.title), (*inside, kind))


async def execute(flow, given: dict, prefix="") -> dict:
    """Run a graph with these inputs and return its outputs by name."""
    graph, specs, run = flow.graph, flow.specs, here()
    if flow.spec.id in within.get():  # Nodes may be nested as deep as anyone likes, only never in a circle.
        raise NodeProblem(f"{flow.spec.title} contains itself.")
    loop = asyncio.get_running_loop()
    values = {}
    for item in graph.params:
        value = given.get(item.name, None if item.default is MISSING else item.default)
        values[Link(INTO, item.name)] = value
        if not types.holds(value, types.maybe(item.type)):
            raise NodeProblem(f"{flow.spec.title}: {item.name} is {item.type}, and received {types.name_of(value)}.")
    futures = {box.name: loop.create_future() for box in graph.boxes}
    readers = {link.box for link, _, _ in graph.links()}

    async def value(link):
        if link.box == INTO:
            return values[link]
        try:
            return (await asyncio.shield(futures[link.box]))[link.port]
        except asyncio.CancelledError:
            raise
        except Exception as error:
            raise Upstream from error

    async def work(box):
        place.set((*here_at, order[box.name]))
        name, spec = prefix + box.name, specs[box.type]
        doing.set(name + "/")
        label = called(box.name, graph, specs)
        sockets, outs = graph.sockets(box.name, specs), graph.outputs(box.name, specs)
        began = monotonic()
        try:
            if spec.early:
                waited = {s.key: s.link for s in sockets if s.link and not s.property}
                arrived = {key: value(link) for key, link in waited.items()}
                arrived |= {s.key: await value(s.link) for s in sockets if s.link and s.property}
            else:
                linked = [s for s in sockets if s.link]
                arrived = dict(zip([s.key for s in linked], await asyncio.gather(*(value(s.link) for s in linked))))
            typing = resolved.takes
            for socket in sockets:
                if spec.early and not socket.property:
                    continue
                item = arrived.get(socket.key)
                if item is None and not socket.optional and not types.optional(socket.type):
                    run.tell(name, "skipped", reason=f"Nothing arrived at {socket.label}.")
                    futures[box.name].set_result({out.key: None for out in outs})
                    return
                wanted = typing.get((box.name, socket.key), "Any")
                if item is not None and not socket.property and not types.holds(item, wanted):
                    raise NodeProblem(f"{socket.label} takes {wanted}, and received {types.name_of(item)}.")
            run.calls += 1
            if run.calls > 20000:
                raise NodeProblem("This run has started more than 20,000 nodes. Check for a node that repeats itself.")
            run.tell(name, "running")
            made = await call(box, spec, sockets, arrived, name + "/")
            result = dict(made)
            for out in outs:
                if out.kept and spec.early and out.kept in waited:  # It did not wait for every input. Hand on what is there.
                    source = futures.get(waited[out.kept].box)
                    there = source is None or source.done() and not source.cancelled() and source.exception() is None
                    result[out.key] = await value(waited[out.kept]) if there else None
                elif out.kept:  # Handed on after the node has done its work, whatever that was.
                    result[out.key] = arrived.get(out.kept)
            for out in outs:
                run.tell(name, "value", port=out.key, value=result.get(out.key))
            run.tell(name, "done", duration=round((monotonic() - began) * 1000))
            futures[box.name].set_result({out.key: result.get(out.key) for out in outs})
        except asyncio.CancelledError:
            run.unsaid((*here_at, order[box.name]))
            futures[box.name].cancel()
            run.tell(name, "stopped")
            raise
        except Upstream as error:
            futures[box.name].set_exception(error)
            futures[box.name].exception()  # Read once here, so Python does not report it a second time.
            run.tell(name, "stopped")
            raise
        except Exception as error:
            run.unsaid((*here_at, order[box.name]))
            if not isinstance(error, NodeProblem) or not getattr(error, "placed", False):
                error = placed(error, label, run.observe is not None)
            run.tell(name, "error", reason=str(error))
            futures[box.name].set_exception(error)
            futures[box.name].exception()
            raise error from None

    async def call(box, spec, sockets, arrived, prefix):
        fixed = [s for s in sockets if not s.property]
        args = [arrived[s.key] for s in fixed if s.key in arrived] if spec.early else \
            filled(spec, [arrived.get(s.key) if s.link else MISSING for s in fixed])
        settings = {}
        for item in spec.fields:
            if item.name in box.dynamic:
                settings[item.name] = choice(item, arrived.get(item.name))
            elif item.name in box.values:
                settings[item.name] = box.values[item.name]
        if spec.flow is not None:
            return await execute(spec.flow, {**args, **settings}, prefix)
        if inspect.iscoroutinefunction(spec.run):
            made = await spec.run(*args, **settings)
        elif getattr(spec.run, "quick", False):
            made = spec.run(*args, **settings)
        else:
            made = await beside(spec.run, *args, **settings)
        if not spec.outputs:
            return {}
        if len(spec.outputs) == 1:
            made = {spec.outputs[0].name: made}
        elif not isinstance(made, dict):
            raise NodeProblem(f"It has {len(spec.outputs)} outputs, so it has to return a dictionary with a value for each.")
        kinds = {out.key: out.type for out in graph.outputs(box.name, specs)}
        for port in spec.outputs:
            kind = resolved.carries.get(Link(box.name, port.name), kinds[port.name])
            if port.type.startswith("=") and port.type[1:] in box.dynamic:  # The type itself came in over a wire.
                kind = settings.get(port.type[1:]) or "Any"
            if made.get(port.name) is not None and not types.holds(made[port.name], kind):
                raise NodeProblem(f"{port.name} was declared as {types.certain(kind)}, and is {types.name_of(made[port.name])}.")
        return made

    resolved = resolve(graph, specs)
    here_at, order = place.get(), {box.name: index for index, box in enumerate(graph.ordered())}
    inside = within.set((*within.get(), flow.spec.id))  # Every box below runs in a copy of this.
    tasks = {box.name: asyncio.ensure_future(work(box)) for box in graph.boxes}
    ends = {tasks[name] for name in tasks if name not in readers} | {
        tasks[item.link.box] for item in graph.results or () if item.link and item.link.box != INTO}
    pending = set(ends)
    try:
        while pending:
            done, pending = await asyncio.wait(pending, return_when=asyncio.FIRST_EXCEPTION)
            if failed := next((task.exception() for task in done if task.exception()), None):
                while isinstance(failed, Upstream):
                    failed = failed.__cause__
                raise failed
        return {item.name: await value(item.link) for item in graph.results or () if item.link}
    finally:
        within.reset(inside)
        # Whatever still runs lost a race. Nobody waits for it.
        rest = [task for task in tasks.values() if not task.done()]
        for task in rest:
            task.cancel()
        await asyncio.gather(*tasks.values(), return_exceptions=True)


async def beside(function, *args, **settings):
    """Run a plain function in a thread. Nobody can stop it there, so when it is given up, nothing waits for it any more."""
    loop, context = asyncio.get_running_loop(), copy_context()
    answer = loop.create_future()

    def settle(made, error):
        if not answer.done():
            answer.set_exception(error) if error else answer.set_result(made)

    def work():
        made = error = None
        try:
            made = context.run(function, *args, **settings)
        except Exception as problem:
            error = RuntimeError("StopIteration") if isinstance(problem, StopIteration) else problem  # No future takes that one.
        except BaseException as problem:  # Such as exit() in a node that somebody wrote.
            error = RuntimeError(type(problem).__name__)
        with suppress(RuntimeError):  # The run is over.
            loop.call_soon_threadsafe(settle, made, error)
    Thread(target=work, daemon=True, name=getattr(function, "__name__", "node")).start()
    return await answer


def filled(spec, args):
    """What a node is called with. An input with nothing in it has the value from the first line of its function.

    MISSING is an input that is not connected. None is one where nothing arrived.
    """
    inside = spec.flow is not None
    first = {} if inside else inspect.signature(spec.run).parameters
    made = []
    for port, value in zip(spec.inputs, args):
        if value is MISSING or value is None and not types.optional(port.type):
            usual = MISSING if inside else first[port.name].default
            value = None if usual is inspect.Parameter.empty else usual
        made.append(value)
    if inside:  # The graph has these values itself, so it is only told what there is.
        return {port.name: value for port, value in zip(spec.inputs, made) if value is not MISSING}
    return made + list(args[len(spec.inputs):])


def lacking(spec, args):
    """The first input that needs a value and is given None. The node then does not run, here as anywhere."""
    ports = [*spec.inputs, *[spec.several] * (len(args) - len(spec.inputs))] if spec.several else spec.inputs
    return next((port for port, value in zip(ports, args) if value is None and not port.optional and not types.optional(port.type)), None)


async def apply(spec, args, index=0):
    """Run a node on these inputs from inside another node. The result is that of its first output when it has one.

    Nothing comes out when an input that needs a value is empty.
    """
    if spec.early or spec.lost:
        raise NodeProblem(spec.lost or f"{spec.title} chooses among its inputs while they arrive, so another node cannot run it.")
    names = [port.name for port in spec.inputs]
    if len(args) > len(names) and not spec.several:
        raise NodeProblem(f"{spec.title} takes {len(names)} input{'s' * (len(names) != 1)}, and gets {len(args)}.")
    if lacks := next((port for port in spec.inputs[len(args):] if not port.optional), None):
        raise NodeProblem(f"{spec.title} also needs {lacks.name}. Add an input for what is the same every time.")
    if lacks := next((item for item in spec.fields if item.default is MISSING), None):
        raise NodeProblem(f"{spec.title} needs its property {lacks.name}. Put it in a node of your own with that set, and use that one.")
    if lacking(spec, args):
        return None
    for port, value in zip(spec.inputs, args):
        if spec.flow is None and value is not None and not types.holds(value, port.type):
            raise NodeProblem(f"{spec.title}: {port.name} takes {port.type}, and received {types.name_of(value)}.")
    args = filled(spec, [*args, *[MISSING] * (len(names) - len(args))])
    run = here()
    run.calls += 1
    if run.calls > 20000:
        raise NodeProblem("This run has started more than 20,000 nodes. Check for a node that repeats itself.")
    place.set((*place.get(), index))  # What it pastes comes in the order of the list.
    if spec.flow is not None:
        if found := next(problems(spec.flow), None):
            raise NodeProblem(f"{spec.title} / {found[0]}: {found[1]}")
        made = await execute(spec.flow, args, f"{doing.get()}{index + 1}/")
    elif inspect.iscoroutinefunction(spec.run):
        made = await spec.run(*args)
    else:
        made = await beside(spec.run, *args)
    return made[spec.outputs[0].name] if len(spec.outputs) == 1 and spec.flow is not None else made


def choice(item, value):
    """The name of a choice may arrive as text. Say what the choices are when it is none of them."""
    if value is None or item.kind != "choice" or not isinstance(value, str) or isinstance(value, Enum):
        return value
    options = [option for option in item.choices if option is not None]
    for option in options:
        names = (option.name, option.value) if isinstance(option, Enum) else (option,)
        if value.casefold().replace("+", "-") in {str(name).casefold() for name in names}:
            return option
    raise NodeProblem(f"{item.name} cannot be {value!r}. Choose " + ", ".join(
        str(option.value if isinstance(option, Enum) else option) for option in options) + ".")


def placed(error, label, watched):
    """The same failure with the name of its node in front. Messages that were written for this are shown in full.

    What Python says can have the words in it that were dictated. It is only told to somebody who is watching a trial.
    """
    from ..post.endpoints import PostError
    if isinstance(error, (NodeProblem, PostError)):
        text = str(error)
    elif isinstance(error, FileNotFoundError):
        text = f"There is no file {error.filename}."
    elif isinstance(error, OSError):
        text = f"{error.strerror or type(error).__name__}: {error.filename or ''}".strip(": ")
    else:
        text = type(error).__name__ + (f": {error}" if watched and str(error) and len(str(error)) < 200 else "")
    made = NodeProblem(f"{label}: {text}")
    made.placed = True
    made.__cause__ = error
    return made


def disk(flow, seen=None) -> set[str]:
    """What this graph does with files, also inside its nodes."""
    seen = {} if seen is None else seen
    for kind, spec in flow.specs.items():
        if kind not in seen:
            seen[kind] = spec.disk
            if spec.flow is not None:
                disk(spec.flow, seen)
    return set(seen.values())


@asynccontextmanager
async def turn(flow):
    """Wait for another run in the same folder when this graph reads files and replaces them.

    Two dictations can be worked on at once. Both would read the same conversation, and the one that is saved
    last would write over what the other had added.
    """
    run, folder = here(), None
    if not run.turn and {"reads", "replaces"} <= disk(flow):
        with suppress(OSError):  # Without a folder there is nothing to share.
            folder = os.open(run.folder, os.O_RDONLY | os.O_DIRECTORY)
    if folder is None:
        yield
        return
    run.turn = True
    try:
        with suppress(OSError):
            await beside(fcntl.flock, folder, fcntl.LOCK_EX)
        yield
    finally:
        run.turn = False
        os.close(folder)  # This gives the turn to the next one, and so does the end of the program.


async def start(flow, given: dict) -> dict:
    """Check the whole graph, then run it. Nothing runs when something is not connected."""
    if found := next(problems(flow), None):
        raise NodeProblem(f"{found[0]}: {found[1]}")
    try:
        async with turn(flow):
            return await execute(flow, given)
    finally:
        here().pastes.sort(key=lambda item: item.place)  # Branches finish in any order. The graph has only one.


def terminal(flow):
    """echo "some words" | python main.graph.py: print what would be pasted, and what the graph returns."""
    import json
    import sys
    text = sys.stdin.read()
    run = Host()
    host.set(run)
    first = next((item.name for item in flow.graph.params), None)
    try:
        made = asyncio.run(start(flow, {first: text} if first else {}))
    except NodeProblem as error:
        raise SystemExit(str(error)) from None
    for item in run.pastes:
        print(item.text)
    for name, value in made.items():
        print(value if isinstance(value, str) else json.dumps(value, ensure_ascii=False, default=str))
