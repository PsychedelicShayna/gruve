"""Runs nodes. Work happens because something downstream wants it, and stops when nothing does.

Calling a node with a value runs it, like any function. Calling it inside a tuple only places it:
the call gives a `Wire` at once, and the tuple as a whole describes what is connected to what. Then
the nodes that nothing else listens to, such as `paste`, start and ask for their inputs, those ask
for theirs, and so on back to what was said. From this one rule follow three others:

- A node that nobody asks for never starts, such as the second choice of `prefer(a, b)`.
- A node that everybody has stopped listening to is stopped, such as the slower one of `first(a, b)`.
- A node that passes nothing on ends that branch, and nothing after it runs.

Every running node has a thread of its own.
"""
from __future__ import annotations

from contextvars import ContextVar, copy_context
import ctypes
from dataclasses import dataclass, field, replace
import functools
import inspect
import itertools
import linecache
from pathlib import Path
import sys
import threading
import time
from types import GeneratorType
from typing import Any

from .envelope import Out, unwrap, wrap
from .tuples import CannotDraw, find_functions, read_drawing, read_face

building: ContextVar[Any] = ContextVar('building', default=None)  # The sheet whose tuple is being read.
attempt: ContextVar[Any] = ContextVar('attempt', default=None)    # What is running in this thread.
_faces: dict[str, tuple[str, dict]] = {}
texts: dict[str, str] = {}  # What files say that are being edited, by path. It goes before what is on disk.


class LetGo(BaseException):
    """Nobody wants the answer any more. It passes `except Exception`, so a node ends as it should."""


class Ticket:
    """Whether the work of one node is still wanted, and how to end what it is waiting for."""

    def __init__(self):
        self.over = threading.Event()
        self.lock = threading.Lock()
        self.threads, self.closers = set(), []

    def check(self):
        if self.over.is_set():
            raise LetGo

    def wait(self, seconds):
        """Sleep, but wake up and stop as soon as nobody wants this any more."""
        if self.over.wait(seconds):
            raise LetGo

    def cancel(self):
        with self.lock:
            if self.over.is_set():
                return
            self.over.set()
            closers = list(self.closers)
            for thread in self.threads:  # Ends plain Python code at its next step.
                ctypes.pythonapi.PyThreadState_SetAsyncExc(ctypes.c_ulong(thread), ctypes.py_object(LetGo))
        for close in closers:
            try:
                close()
            except Exception:
                pass

    def call(self, function, *args, **options):
        """Call someone's code so that `cancel` can end it, and only it."""
        me = threading.get_ident()
        with self.lock:
            self.check()
            self.threads.add(me)
        try:
            return function(*args, **options)
        finally:
            with self.lock:
                self.threads.discard(me)
                ctypes.pythonapi.PyThreadState_SetAsyncExc(ctypes.c_ulong(me), None)


class Line:
    """One output of one running node: what has come out so far, in order."""

    def __init__(self, run, task=None):
        self.run, self.task = run, task
        self.arrivals, self.taps = [], []
        self.is_closed = self.was_tapped = False

    def send(self, envelope):
        with self.run.changed:
            self.arrivals.append((next(self.run.numbers), envelope))
            self.run.changed.notify_all()

    def close(self):
        with self.run.changed:
            self.is_closed = True
            self.run.changed.notify_all()


class Tap:
    """One listener on a line. Going through it asks for the values, and waits for each."""

    def __init__(self, line, wire=None):
        self.line, self.wire, self.place, self.is_over = line, wire, 0, False
        line.taps.append(self)
        line.was_tapped = True

    @property
    def number(self):
        """The turn of the next value, or None if none has come."""
        return None if self.is_over or self.place >= len(self.line.arrivals) else self.line.arrivals[self.place][0]

    @property
    def is_finished(self):
        return self.is_over or self.line.is_closed and self.place >= len(self.line.arrivals)

    def want(self):
        if self.line.task and not self.is_over:
            self.line.task.start()

    def take(self):
        self.place += 1
        envelope = self.line.arrivals[self.place - 1][1]
        if attempt.get():
            attempt.get().took(self)
        return envelope

    def let_go(self):
        with self.line.run.changed:
            if self.is_over:
                return
            self.is_over = True
            self.line.taps.remove(self)
            self.line.run.changed.notify_all()
        if self.line.task:
            self.line.task.reconsider()

    def __iter__(self):
        return arrivals((self,))


def arrivals(taps, deadline=None):
    """What comes out of several taps, in the order it comes. Asks for all of them first."""
    ticket = attempt.get().ticket if attempt.get() else None
    taps = tuple(taps)
    for tap in taps:
        tap.want()
    while taps:
        with taps[0].line.run.changed:
            def is_time():
                return ticket and ticket.over.is_set() or any(tap.number is not None for tap in taps) or all(
                    tap.is_finished for tap in taps)

            left = None if deadline is None else max(0, deadline - time.monotonic())
            came = taps[0].line.run.changed.wait_for(is_time, left)
            if ticket:
                ticket.check()
            ready = [tap for tap in taps if tap.number is not None]
            if not came or not ready:
                return
            envelope = min(ready, key=lambda tap: tap.number).take()
        yield envelope


class Wire:
    """What a call gives inside a tuple. `weigh.easy` is one output of several, and `said | trim` is `trim(said)`."""

    def __init__(self, lines, name='', at_once=False, pin='', task=None):
        self._lines, self._name, self._at_once, self._pin, self._task = lines, name, at_once, pin, task

    def __getattr__(self, pin):
        if pin.startswith('_') or pin not in self._lines:
            has = ', '.join(name for name in self._lines if name) or 'only one output'
            raise AttributeError(f'`{self._name}` has {has}, not `{pin}`')
        return Wire({'': self._lines[pin]}, self._name, self._at_once, pin)

    def __or__(self, node):
        if isinstance(node, Wire) and node._task and node._task.missing:  # said | ask(model=...)
            node._task.inputs = {node._task.missing.pop(0): self._tap(), **node._task.inputs}
            return node
        return node(self) if isinstance(node, Node) else NotImplemented

    def _tap(self):
        if '' not in self._lines:
            names = ', '.join(self._lines)
            raise CannotDraw(f'`{self._name}` has several outputs ({names}). Say which one' if names
                             else f'`{self._name}` gives nothing, so nothing can be wired to it')
        return Tap(self._lines[''], self)


def hold(run, value, name=''):
    """A wire that already has its value."""
    line = Line(run)
    line.send(wrap(value))
    line.close()
    return Wire({'': line}, name)


class Task:
    """One node in one tuple while that runs."""

    def __init__(self, sheet, name, node, inputs, settings):
        self.sheet, self.run, self.name, self.node = sheet, sheet.run, name, node
        self.path = f'{sheet.path}/{name}'.strip('/')
        self.settings = settings
        self.inputs = {key: tuple(wire._tap() for wire in value) if isinstance(value, tuple) else value._tap()
                       for key, value in inputs.items()}
        self.at_once = any(wire._at_once for value in inputs.values()
                           for wire in (value if isinstance(value, tuple) else (value,)))
        self.missing = [key for key in node.face.inputs if key not in inputs]
        self.lines = {pin: Line(self.run, self) for pin in node.face.outputs}
        self.ticket, self.relays = Ticket(), []
        self.is_started = self.is_over = False
        self.runs = self.sent = 0
        self.failure = ''

    def taps(self):
        return itertools.chain.from_iterable(
            value if isinstance(value, tuple) else (value,) for value in self.inputs.values())

    def say(self, what, **more):
        self.run.say(self.path, what, **more)

    def start(self):
        with self.run.changed:
            if self.is_started or self.is_over:
                return
            self.is_started = True
        threading.Thread(target=copy_context().run, args=(self.work,), daemon=True).start()

    def reconsider(self):
        """Somebody stopped listening. Go on as long as anybody else does."""
        with self.run.changed:
            tapped = [line for line in self.lines.values() if line.was_tapped]
            if self.is_over or not tapped or any(line.taps for line in tapped):
                return
            if not self.is_started:
                self.is_started = True
                self.end('not needed')
                return
        for tap in list(self.relays):
            tap.let_go()
        # What is drawn ends by itself, part by part, so that its own acts still happen.
        if not self.node.face.is_drawn:
            self.ticket.cancel()
            with self.run.changed:
                self.run.changed.notify_all()

    def end(self, state, **more):
        with self.run.changed:
            if self.is_over:
                return
            self.is_over = True
            self.state = state
            for line in self.lines.values():
                line.close()
            self.say(state, **more)
            self.run.changed.notify_all()
        for tap in list(self.taps()):
            tap.let_go()

    def rounds(self):
        """The inputs of each run of this node, as {name: envelope}.

        With several inputs, the first of each go together, then the second of each. An input that
        gives only one value keeps it for all of them.
        """
        if len(self.inputs) == 1:
            (name, tap), = self.inputs.items()
            for envelope in tap:
                yield {name: envelope}
            return
        streams = {name: arrivals((tap,)) for name, tap in self.inputs.items()}
        for tap in self.taps():
            tap.want()
        last = {}
        while True:
            fresh = {name: envelope for name, stream in streams.items() if (envelope := next(stream, None)) is not None}
            last |= fresh
            if not fresh or len(last) < len(streams):
                return
            yield dict(last)

    def work(self):
        attempt.set(Attempt(self))
        threads = []
        try:
            if self.missing:
                self.run.failures.append((self.path, f'waits for a wire at {", ".join(self.missing)}'))
                self.failure = self.run.failures[-1][1]
                return self.end('unwired', text=', '.join(self.missing))
            if self.node.face.is_rule:
                attempt.get().relay()
            elif not self.inputs:
                attempt.get().go({})
            else:
                for given in self.rounds():
                    if self.at_once:
                        thread = threading.Thread(
                            target=copy_context().run, args=(Attempt(self).go, given), daemon=True
                        )
                        thread.start()
                        threads.append(thread)
                    else:
                        Attempt(self).go(given)
            for thread in threads:
                thread.join()
        except LetGo:
            return self.end('let go')
        except Exception as problem:  # Reading the inputs of a node cannot normally fail.
            self.fail(problem)
        if self.failure:
            self.end('failed', text=self.failure)
        elif self.ticket.over.is_set() or self.node.face.is_drawn and self.relays and all(
                tap.is_over and not tap.line.is_closed for tap in self.relays):
            self.end('let go')
        elif not self.runs and not self.node.face.is_rule:
            self.end('not reached')
        else:
            self.end('done' if self.sent or not self.lines else 'nothing')

    def fail(self, problem):
        self.failure = explain(problem, self.node)
        self.run.failures.append((self.path, self.failure))


class Attempt:
    """One run of a node, with one set of inputs."""

    def __init__(self, task):
        self.task, self.run, self.ticket = task, task.run, task.ticket
        self.facts = {}
        self.began = time.monotonic()
        self.came_from, self.sent = (), itertools.count()

    def took(self, tap):
        """A value was taken from a wire. The canvas shows it moving."""
        if tap.wire and tap.wire._name:
            pin = f'.{tap.wire._pin}' if tap.wire._pin else ''
            # What a drawing takes from inside itself is what it gives.
            self.task.say('gave' if tap in self.task.relays else 'took', of=f'{tap.wire._name}{pin}')

    def send(self, pin, value):
        if value is None:
            return
        line = self.task.lines.get(pin)
        if line is None:
            names = ', '.join(name for name in self.task.lines if name) or 'no named outputs'
            raise ValueError(f'gave something to `{pin}`, but it has {names}')
        self.ticket.check()
        envelope = wrap(value)
        took = time.monotonic() - self.began
        if not self.task.node.face.is_rule:  # A rule only passes on what others made.
            envelope = replace(envelope, source=self.task.name or self.task.node.face.name, took=took,
                               facts={**envelope.facts, **self.facts},
                               order=(*(self.came_from[0].order if self.came_from else ()), next(self.sent)),
                               came_from=tuple(item for item in self.came_from if item is not envelope))
        self.task.sent += 1
        self.task.say('made', out=pin, text=preview(envelope.value), took=round(took, 3), facts=dict(self.facts))
        line.send(envelope)

    def settle(self, result):
        """Send what a node returned to where it belongs: nothing, one value, one per output, or one after another."""
        if isinstance(result, Out):
            for pin, value in result.values.items():
                self.send(pin, value)
        elif isinstance(result, GeneratorType):
            while True:
                try:
                    item = self.ticket.call(next, result)
                except StopIteration:
                    return
                self.settle(item)
        elif self.task.lines and '' not in self.task.lines and result is not None:
            names = ', '.join(self.task.lines)
            raise ValueError(f'has the outputs {names}, so it has to return Out({next(iter(self.task.lines))}=…)')
        elif self.task.lines:
            self.send('', result)

    def relay(self):
        """A rule sees the wires themselves, and passes on what it lets through."""
        taps = next(iter(self.task.inputs.values()), ())
        self.settle(self.task.node.function(*taps, **self.task.settings))

    def go(self, given):
        attempt.set(self)
        task = self.task
        self.came_from = tuple(given.values())
        self.began = time.monotonic()
        with self.run.changed:
            task.runs += 1
        task.say('running', run=task.runs)
        try:
            if task.node.face.is_drawn:
                self.draw(given)
            else:
                values = {name: envelope if name in task.node.wants_envelope else envelope.value
                          for name, envelope in given.items()}
                self.settle(self.ticket.call(task.node.function, **values, **task.settings))
        except LetGo:
            self.ticket.over.set()
        except Exception as problem:
            if not self.ticket.over.is_set():
                task.fail(problem)

    def draw(self, given):
        """Run the tuple inside: a circuit in a circuit, with wires of its own."""
        task = self.task
        sheet = Sheet(self.run, task.path, task.node)
        sheet.draw({name: hold(self.run, envelope, name) for name, envelope in given.items()}, task.settings)
        outs = {pin: wire._tap() for pin, wire in sheet.results.items() if pin in task.lines}
        task.relays += outs.values()
        sheet.seal()

        def pass_on(pin, tap):
            attempt.set(self)
            for envelope in tap:
                task.sent += 1
                task.lines[pin].send(envelope)
                task.say('made', out=pin, text=preview(envelope.value), took=round(time.monotonic() - self.began, 3))

        threads = [threading.Thread(target=copy_context().run, args=(pass_on, pin, tap), daemon=True)
                   for pin, tap in outs.items()]
        for thread in threads:
            thread.start()
        sheet.wait()
        for thread in threads:
            thread.join()


class Sheet:
    """One reading of a tuple. The calls in it only place tasks, and nothing starts before all of them stand."""

    def __init__(self, run, path, node):
        self.run, self.path, self.node = run, path, node
        self.tasks, self.results = [], {}

    def place(self, node, args, options, spot):
        name = self.node.drawing.calls.get(spot) if self.node.drawing else None
        if not name or any(task.name == name for task in self.tasks):
            name = f'{node.face.name}_{len(self.tasks)}'
        inputs, settings = {}, {}
        if node.face.many:
            inputs[node.face.many] = tuple(
                item if isinstance(item, Wire) else hold(self.run, item) for item in args if item is not None)
            settings = options
        else:
            names = [*node.face.inputs, *(setting.name for setting in node.face.settings)]
            if len(args) > len(names):
                raise CannotDraw(f'`{node.face.name}` takes {len(names)} inputs, not {len(args)}')
            for key, value in {**dict(zip(names, args)), **options}.items():
                if key not in names:
                    raise CannotDraw(f'`{node.face.name}` has no `{key}`')
                if isinstance(value, Wire):
                    inputs[key] = value
                elif key in node.face.inputs:
                    if value is not None:
                        inputs[key] = hold(self.run, value)
                else:
                    settings[key] = value
        task = Task(self, name, node, inputs, settings)
        self.tasks.append(task)
        return Wire(task.lines, name, node.is_at_once, task=task)

    def draw(self, wires, settings):
        token = building.set(self)
        try:
            result = self.node.function(**wires, **settings)
        finally:
            building.reset(token)
        if isinstance(result, Out):
            self.results = {pin: wire if isinstance(wire, Wire) else hold(self.run, wire)
                            for pin, wire in result.values.items() if wire is not None}
        elif isinstance(result, Wire):
            self.results = {'': result} if '' in result._lines else {}
        elif result is not None:
            self.results = {'': hold(self.run, result)}

    def seal(self):
        for task in self.tasks:
            if not any(line.was_tapped for line in task.lines.values()):
                task.start()

    def wait(self):
        with self.run.changed:
            self.run.changed.wait_for(lambda: all(task.is_over for task in self.tasks))


class Run:
    """Everything that belongs to one time that words went through."""

    def __init__(self, world, tell=None):
        self.changed = threading.Condition(threading.RLock())
        self.numbers = itertools.count()
        self.world, self.tell = world, tell
        self.failures, self.acts = [], []
        self.began = time.monotonic()

    def say(self, at, what, **more):
        if self.tell:
            with self.changed:
                self.tell({'t': round(time.monotonic() - self.began, 3), 'at': at, 'is': what, **more})

    def act(self, kind, text, **details):
        """Do something in the world: the only way that words leave."""
        task = attempt.get().task if attempt.get() else None
        self.world.act(kind, text, **details)
        with self.changed:
            self.acts.append((kind, text))
        self.say(task.path if task else '', 'act', act=kind, text=text, details=details)


@dataclass
class Outcome:
    values: dict = field(default_factory=dict)    # What came out, as {output: [envelope, ...]}.
    acts: list = field(default_factory=list)      # What was done, as [(kind, text), ...].
    failures: list = field(default_factory=list)  # What went wrong, as [(node, reason), ...].
    cause: str = ''  # What went wrong on the way to the end, if nothing came out because of it.

    @property
    def value(self):
        return next((envelopes[0].value for envelopes in self.values.values() if envelopes), None)

    @property
    def words(self):
        """What goes into the window, in one text: what was pasted on the way, and what came out at the end."""
        texts = [text for kind, text in self.acts if kind == 'paste']
        for envelopes in self.values.values():
            for envelope in envelopes:
                value = envelope.value
                texts += map(str, value) if isinstance(value, tuple) else [str(value)]
        return '\n'.join(texts)

    @property
    def problem(self):
        """Why the words got nowhere, or '' if they did, or if the graph means nothing to come of them."""
        if self.words:
            return ''
        return self.cause or (self.failures[0][1] if self.failures and not self.acts else '')


class Node:
    """A function that can stand in a graph. Everything that shows about it is in its `def` line."""

    def __init__(self, function, out=(), makes='', is_rule=False, is_at_once=False):
        functools.update_wrapper(self, function)
        self.function, self.is_at_once = function, is_at_once
        self.face = self._find_face(out, is_rule)
        self.wants_envelope = {name for name, word in inspect.signature(function).parameters.items()
                               if 'Envelope' in str(word.annotation)}

    def _find_face(self, out, is_rule):
        """From the text of its file, exactly as the canvas reads it."""
        filename = self.function.__code__.co_filename
        source = texts.get(filename) or ''.join(linecache.getlines(filename, self.function.__globals__))
        if _faces.get(filename, ('',))[0] != source:
            import ast
            try:
                found = find_functions(ast.parse(source))
            except SyntaxError:
                found = {}
            _faces[filename] = source, {name: face for name, item in found.items() if (face := read_face(item))}
        face = _faces.get(filename, ('', {}))[1].get(self.function.__name__)
        if face:
            self.source = source
            return face
        from .tuples import Face, Setting
        self.source = ''
        words = inspect.signature(self.function).parameters.values()
        return Face(
            self.function.__name__,
            tuple(word.name for word in words if word.default is word.empty and word.kind in (0, 1)),
            next((word.name for word in words if word.kind == word.VAR_POSITIONAL), ''),
            tuple(Setting(word.name, repr(word.default)) for word in words if word.default is not word.empty),
            tuple(out) or (() if self.function.__annotations__.get('return', 1) in (None, 'None') else ('',)),
            inspect.getdoc(self.function) or '',
            False,
            is_rule,
        )

    @functools.cached_property
    def drawing(self):
        def find_face(name):
            found = self.function.__globals__.get(name)
            return found.face if isinstance(found, Node) else None

        return read_drawing(self.source, self.face.name, find_face) if self.face.is_drawn else None

    def __call__(self, *args, **options):
        sheet = building.get()
        frame = sys._getframe(1)
        if frame.f_code is Wire.__or__.__code__:
            frame = frame.f_back
        if sheet and (frame.f_code is sheet.node.function.__code__ or any(
                isinstance(item, Wire) for item in (*args, *options.values()))):
            places = itertools.islice(frame.f_code.co_positions(), frame.f_lasti // 2, None)
            row, end_row, column, end_column = next(places)
            return sheet.place(self, args, options, (row, column, end_row, end_column))
        if self.face.is_drawn or self.face.is_rule:
            running = attempt.get()
            world = running.run.world if running else None
            outcome = run(self, *args, world=world, **options)
            if outcome.problem:
                raise RuntimeError(outcome.problem)
            return outcome.value if self.face.outputs in ((), ('',)) else Out(
                **{pin: envelopes[0].value for pin, envelopes in outcome.values.items() if envelopes})
        bound = inspect.signature(self.function).bind(*args, **options)
        for name, value in bound.arguments.items():
            bound.arguments[name] = wrap(value) if name in self.wants_envelope else unwrap(value)
        return self.function(*bound.args, **bound.kwargs)

    def __ror__(self, value):
        """"text" | trim, for trying things out."""
        return self(value)

    def __repr__(self):
        return f'<node {self.face.name}>'


def node(function=None, *, out: tuple[str, ...] = (), makes: str = '') -> Any:
    """Make a function a node, so that it can stand in a graph.

        @node
        def shout(said, mark='!'):
            \"\"\"Say it louder.\"\"\"
            return said.upper() + mark

    What shows on the canvas is its `def` line: each parameter is an input, each parameter with a
    default is a setting, and `-> None` means that nothing comes out. Several outputs have names, as
    in `@node(out=('easy', 'hard'))`, and are used with `Out(easy=...)`.

    Return None to pass nothing on. Use `yield` to pass on several things, one after another.

    If the whole body is one tuple with [-1], the node is made of nodes, and can be opened and drawn.
    """
    def make(function):
        return Node(function, out, makes)

    return make(function) if function else make


def rule(function=None, *, at_once: bool = False) -> Any:
    """Make a function a rule for wires that meet. It gets the wires themselves, not what is on them."""
    def make(function):
        return Node(function, is_rule=True, is_at_once=at_once)

    return make(function) if function else make


def run(node, *args, world=None, tell=None, **settings) -> Outcome:
    """Run a node on values, with everything that hangs on it, and wait until all of it has ended."""
    this = Run(world or find_world(), tell)
    outer = Sheet(this, '', node)
    outer.node = replace_drawing(node)
    token = building.set(None)
    try:
        wire = outer.place(node, args, settings, None)
    finally:
        building.reset(token)
    task = outer.tasks[0]
    task.name = task.path = ''
    taps = {pin: Tap(line) for pin, line in wire._lines.items()}
    task.start()
    outer.wait()
    values = {pin: [envelope for _, envelope in tap.line.arrivals] for pin, tap in taps.items()}
    cause = next(filter(None, map(find_cause, taps.values())), '') if not any(values.values()) else ''
    return Outcome(values, this.acts, this.failures, cause)


def find_cause(tap) -> str:
    """What went wrong on the way to here, if nothing came because of it."""
    task = tap.line.task
    if tap.line.arrivals or not task:
        return ''
    if task.failure:
        return f'{task.path}: {task.failure}'.lstrip(': ')
    if task.runs and not task.node.face.is_rule and not task.node.face.is_drawn:
        return ''  # It decided to pass nothing on.
    return next(filter(None, map(find_cause, (*task.relays, *task.taps()))), '')


class replace_drawing:
    """The outermost sheet has no tuple of its own."""

    def __init__(self, node):
        self.function, self.drawing = node.function, None


def preview(value, most=4000):
    text = ' / '.join(map(str, value)) if isinstance(value, tuple) else str(value)
    return text if len(text) <= most else f'{text[:most]}…'


def explain(problem, node):
    """What went wrong, with the line of the person's own code where it did."""
    rows, trace, file = [], problem.__traceback__, node.function.__code__.co_filename
    while trace:
        if trace.tb_frame.f_code.co_filename == file and Path(file).parent != Path(__file__).parent:
            rows.append(trace.tb_lineno)
        trace = trace.tb_next
    said = str(problem) or type(problem).__name__
    if isinstance(problem, (NameError, TypeError, AttributeError, KeyError, IndexError, ZeroDivisionError)):
        said = f'{type(problem).__name__}: {said}'
    return f'{said} (line {rows[-1]})' if rows else said


# What the library uses ---------------------------------------------------------------------------

def pause(seconds: float) -> None:
    """Wait, and stop waiting as soon as nobody wants the answer any more."""
    running = attempt.get()
    running.ticket.wait(seconds) if running else time.sleep(seconds)


def note(**facts: Any) -> None:
    """Write facts on the envelope that this node is about to send, such as note(sure=0.9)."""
    if attempt.get():
        attempt.get().facts.update(facts)


def find_world():
    """Where this run may reach. Trying a node in plain Python does nothing outside, and asks nobody."""
    if attempt.get():
        return attempt.get().run.world
    from .world import World
    return World(does=False, asks=False)


def act(kind: str, text: str, **details: Any) -> None:
    """Do something with words outside of the graph. While you try it out, it waits for your click."""
    running = attempt.get()
    running.run.act(kind, text, **details) if running else find_world().act(kind, text, **details)
