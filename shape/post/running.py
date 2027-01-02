"""Run a graph on one envelope.

Nothing here knows what a node does. An envelope goes in at `heard`. Each node that receives one runs
in its own thread and its result goes along every edge that leaves it. A node whose input edges can
bring nothing more is closed, and the run ends when every node is closed. The gate of a node decides
what happens when envelopes arrive: side by side, one by one, only the first, or all together.

All bookkeeping happens in the thread that called `run`. The threads of the nodes only do the work
of their node and hand the result back, so no lock is needed.
"""
from collections import deque
import contextvars
from dataclasses import dataclass, field, replace
import queue
import threading
import time
import traceback

from .envelope import Envelope
from .wiring import ONCE

GRACE = 2.0  # Seconds a cancelled node gets to return before the run stops waiting for it.


class Cancelled(Exception):
    """Raised inside a node whose result is no longer wanted."""


@dataclass
class Step:
    """What one placed node did in a run."""
    name: str
    state: str = 'waiting'  # waiting, running, done, nothing, failed, skipped, cancelled
    outputs: list = field(default_factory=list)
    runs: int = 0
    started: float | None = None  # Seconds after the run began.
    seconds: float = 0.0
    inside: list = field(default_factory=list)  # The runs of the graph inside, if this node is a graph.


@dataclass
class Event:
    kind: str  # heard, start, done, skip, cancel, effect, finish
    name: str | None = None
    envelope: Envelope | None = None
    detail: object = None
    path: tuple = ()  # The graph nodes this happened inside, outermost first.


@dataclass
class Take:
    """One run of a graph: what was heard, what every node gave, and what was done with it."""
    graph: object
    heard: Envelope
    steps: dict
    result: Envelope = Envelope(None, why='the graph gives no result')
    seconds: float = 0.0

    def __getitem__(self, name):
        """The last envelope a node gave, by the name it has in the graph."""
        outputs = self.steps[name].outputs
        return outputs[-1] if outputs else Envelope(None, why=self.steps[name].state)


class Now:
    """What a running node can reach: the world it acts in and whether it is still wanted."""

    def __init__(self, world, token=None, stopped=None, name=None, path=(), report=None, step=None, graphs=()):
        self.world, self.name, self.path = world, name, path
        self._token, self._stopped, self._report, self._step = token, stopped, report, step
        self.graphs = graphs  # The graphs this node runs inside, outermost first.

    @property
    def cancelled(self):
        return bool(self._token and self._token.is_set()) or bool(self._stopped and self._stopped())

    def report(self, kind, detail=None, envelope=None):
        if self._report:
            self._report(Event(kind, self.name, envelope, detail, self.path))


_now = contextvars.ContextVar('gruve_post_now', default=None)
_loose = None


def now():
    """The run this code is part of. Outside a run: a rehearsal that only notes what would happen."""
    current = _now.get()
    if current is not None:
        return current
    global _loose
    if _loose is None:
        from .world import Rehearsal
        _loose = Now(Rehearsal(speed=0))
    return _loose


def cancelled():
    """True once the result of this node is not wanted any more, as after losing a race."""
    return now().cancelled


def pause(seconds):
    """Wait, but stop at once with Cancelled when the result is not wanted any more."""
    current = now()
    until = time.monotonic() + seconds
    while True:
        if current.cancelled:
            raise Cancelled
        left = until - time.monotonic()
        if left <= 0:
            return
        time.sleep(min(left, 0.01))


class _State:
    __slots__ = ('open', 'arrived', 'active', 'waiting', 'taken', 'cancelled', 'closed')

    def __init__(self, inputs):
        self.open = [True] * inputs
        self.arrived = [[] for _ in range(inputs)]
        self.active = set()
        self.waiting = deque()
        self.taken = self.cancelled = self.closed = False


class _Run:
    def __init__(self, graph, world, report, stopped, path, graphs=()):
        self.graph, self.world, self.path = graph, world, path
        self.graphs = (*graphs, graph)
        self.stopped = stopped or (lambda: False)
        self._listener = report
        self.inbox = queue.Queue()
        self.state = {placed: _State(len(placed.inputs)) for placed in graph.placed}
        self.steps = {placed.name: Step(placed.name) for placed in graph.placed}
        self.feeds = {placed: graph.feeds(placed) for placed in [None, *graph.placed]}
        self.unclosed = len(graph.placed)
        self.began = time.perf_counter()
        self.stopping = None  # When the whole run was told to stop.

    def report(self, event):
        if self._listener:
            self._listener(event)

    def note(self, kind, placed=None, envelope=None, detail=None):
        self.report(Event(kind, placed.name if placed else None, envelope, detail, self.path))

    def go(self, heard, limit):
        heard = replace(heard, route=())
        take = Take(self.graph, heard, self.steps)
        self.note('heard', envelope=heard)
        if heard.is_just:
            self._send(None, heard)
        for consumer, index in self.feeds[None]:
            self._input_closed(consumer, index)
        for placed in self.graph.placed:
            if not placed.inputs:
                self._settle(placed)  # Not wired to anything, so it can never run.
        while self.unclosed:
            try:
                self._finished(*self.inbox.get(timeout=0.02))
            except queue.Empty:
                pass
            late = limit is not None and time.perf_counter() - self.began > limit
            if self.stopped() or late:
                self._stop('took too long' if late else 'stopped')
            if self.stopping is not None and time.perf_counter() - self.stopping > GRACE:
                break  # A node that ignores cancelling keeps its thread. Its result is dropped.
        outputs = self.steps[self.graph.result.name].outputs if self.graph.result else []
        take.result = next((o for o in outputs if o.is_just), outputs[-1] if outputs else take.result)
        take.seconds = time.perf_counter() - self.began
        self.note('finish', envelope=take.result)
        return take

    # Envelopes on their way.

    def _send(self, source, envelope):
        for consumer, index in self.feeds[source]:
            output = consumer.inputs[index].output
            if output is None or output in envelope.route:
                self._arrive(consumer, index, envelope)

    def _arrive(self, consumer, index, envelope):
        state = self.state[consumer]
        if state.closed or state.cancelled:
            return
        gate = consumer.gate
        if gate == 'each':
            self._start(consumer, envelope)
        elif gate == 'queue':
            if state.active:
                state.waiting.append(envelope)
            else:
                self._start(consumer, envelope)
        elif gate in ('first', 'race'):
            if state.taken:
                return
            state.taken = True
            self._start(consumer, envelope)
            if gate == 'race':
                for other, edge in enumerate(consumer.inputs):
                    if other != index:
                        self._cancel_behind(edge)
        else:
            state.arrived[index].append(envelope)
            if gate == 'prefer':
                self._take_preferred(consumer)

    def _input_closed(self, consumer, index):
        state = self.state[consumer]
        state.open[index] = False
        if state.closed or state.cancelled:
            return
        if consumer.gate == 'prefer':
            self._take_preferred(consumer)
        elif consumer.gate == 'gather' and not state.taken and not any(state.open):
            state.taken = True
            parts = tuple(self._part(consumer, i) for i in range(len(consumer.inputs)))
            lead = next((part for part in parts if part.is_just), None)
            if lead is not None:
                self._start(consumer, Envelope(lead.text, dict(lead.data), parts=parts))
        self._settle(consumer)

    def _part(self, consumer, index):
        arrived = self.state[consumer].arrived[index]
        if arrived:
            return arrived[0]
        source = consumer.inputs[index].placed
        outputs = self.steps[source.name].outputs if source else []
        if outputs and not outputs[-1].is_just:
            return outputs[-1]
        return Envelope(None, why='nothing arrived', trail=(source.name,) if source else ())

    def _take_preferred(self, consumer):
        state = self.state[consumer]
        if state.taken:
            return
        for index in range(len(consumer.inputs)):
            if state.arrived[index]:
                state.taken = True
                self._start(consumer, state.arrived[index][0])
                return
            if state.open[index]:
                return  # An edge earlier in the list may still bring something.

    # The work of one node.

    def _start(self, placed, envelope):
        state, step = self.state[placed], self.steps[placed.name]
        token = threading.Event()
        state.active.add(token)
        step.runs += 1
        step.state = 'running'
        if step.started is None:
            step.started = time.perf_counter() - self.began
        self.note('start', placed, envelope)
        threading.Thread(target=self._work, args=(placed, envelope, token), daemon=True,
                         name=f'post:{placed.name}').start()

    def _work(self, placed, envelope, token):
        current = Now(self.world, token, self.stopped, placed.name, self.path, self.report,
                      self.steps[placed.name], self.graphs)
        reset = _now.set(current)
        began = time.perf_counter()
        try:
            result = placed.node.run(replace(envelope, route=()))
            unknown = [name for name in result.route if name not in placed.node.outputs]
            if unknown:
                raise ValueError(f'{placed.node.name} has no output named {unknown[0]!r}')
        except Cancelled:
            result = None
        except Exception as error:  # A node is the user's code. Its failure is a result, not a crash.
            result = Envelope(None, why=f'{type(error).__name__}: {error}', failed=True,
                              data={'traceback': traceback.format_exc(limit=-3)})
        finally:
            _now.reset(reset)
        took = time.perf_counter() - began
        trail = (*envelope.trail, placed.name) if not envelope.parts else (placed.name,)
        self.inbox.put((placed, None if result is None else replace(result, trail=trail, took=took), token))

    def _finished(self, placed, result, token):
        state, step = self.state[placed], self.steps[placed.name]
        state.active.discard(token)
        if result is None and not state.cancelled:
            # The node noticed that the run was stopped before this thread did.
            step.state = 'cancelled'
            self.note('cancel', placed, detail='stopped')
            self._stop('stopped')
        if state.cancelled:
            self._settle(placed)
            return
        step.outputs.append(result)
        step.seconds = result.took
        if not state.active:
            step.state = ('failed' if any(o.failed for o in step.outputs) else
                          'done' if any(o.is_just for o in step.outputs) else 'nothing')
        self.note('done', placed, result)
        if result.is_just:
            self._send(placed, result)
        if state.waiting and not state.active and not state.cancelled:
            self._start(placed, state.waiting.popleft())
        self._settle(placed)

    def _settle(self, placed):
        """Close the node once it can give nothing more, and tell the nodes it feeds."""
        state = self.state[placed]
        if state.closed or state.active or state.waiting:
            return
        if not (state.cancelled or (state.taken and placed.gate in ONCE) or not any(state.open)):
            return
        state.closed = True
        self.unclosed -= 1
        step = self.steps[placed.name]
        if not step.runs:
            step.state = 'skipped'
            self.note('skip', placed)
        for consumer, index in self.feeds[placed]:
            self._input_closed(consumer, index)

    # Cancelling.

    def _cancel_behind(self, edge):
        """Cancel the node behind an edge whose envelope is no longer wanted, unless something else
        still waits for that node. Then go on to what feeds it."""
        source = edge.placed
        if source is None:
            return
        state = self.state[source]
        if state.closed or state.cancelled:
            return
        for consumer, _ in self.feeds[source]:
            other = self.state[consumer]
            if not (other.cancelled or other.closed or (other.taken and consumer.gate in ONCE)):
                return
        self._cancel(source, 'lost the race')

    def _cancel(self, placed, why):
        state = self.state[placed]
        if state.closed or state.cancelled:
            return
        state.cancelled = True
        self._drop(placed, why)
        for edge in placed.inputs:
            self._cancel_behind(edge)
        self._settle(placed)

    def _stop(self, why):
        """Give up the whole run. Every node is cancelled before any of them is closed: a node that
        closes tells the nodes it feeds, and one of those would start on its fallback, and paste,
        if it were not cancelled yet."""
        if self.stopping is not None:
            return
        self.stopping = time.perf_counter()
        live = [placed for placed in self.graph.placed if not self.state[placed].closed]
        for placed in live:
            self.state[placed].cancelled = True
        for placed in live:
            self._drop(placed, why)
            self._settle(placed)

    def _drop(self, placed, why):
        """End the work of a cancelled node. Only work that was under way is cancelled: what was done
        stays done, and a node that never ran is skipped."""
        state = self.state[placed]
        state.waiting.clear()
        if state.active:
            for token in state.active:
                token.set()
            self.steps[placed.name].state = 'cancelled'
            self.note('cancel', placed, detail=why)


def run(graph, heard, world=None, report=None, stopped=None, limit=None):
    """Run the graph on what was heard. `report` gets an Event for everything that happens, from the
    calling thread. `stopped` is asked now and then whether to give up."""
    if world is None:
        from .world import Rehearsal
        world = Rehearsal()
    return _Run(graph, world, report, stopped, ()).go(heard, limit)


def run_inside(graph, envelope):
    """Run a graph that is placed as a node in the graph now running, in the same world."""
    outer = now()
    if any(graph.origin == other.origin if graph.origin else graph is other for other in outer.graphs):
        raise RecursionError(f'{graph.name} is placed inside itself')
    inner = _Run(graph, outer.world, outer._report, lambda: outer.cancelled, (*outer.path, outer.name),
                 outer.graphs)
    take = inner.go(envelope, None)
    if outer._step is not None:
        outer._step.inside.append(take)
    if outer.cancelled:
        raise Cancelled
    failed = next((step for step in take.steps.values() if step.state == 'failed'), None)
    if failed is not None and not take.result.is_just:
        return Envelope(None, why=f'{failed.name}: {failed.outputs[-1].why}', failed=True)
    return take.result
