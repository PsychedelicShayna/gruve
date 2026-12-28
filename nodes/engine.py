"""Run a graph: start what is needed, hand values along the wires, and tell what became of each node.

Each node works in a thread of its own, which first starts its inputs and waits for them. Before anything
starts, every node reserves its inputs, and it releases them when it is done. A node that nobody reserves
any more is stopped, so those that lose in `first` cost no more time. The right side of an `or` starts only
when the left side brought nothing.
"""
import ast
from collections import namedtuple
from functools import partial
import threading
import time
from types import CoroutineType, FunctionType, GeneratorType

from . import library, now, reader
from .library import Value

# What became of a node. `state` is 'value', 'nothing', 'failed', 'cancelled' or 'idle' if it never
# started, and `why` explains it.
# After a failure, `file` and `line` say where it is and `node` in which node. `cause` is that failure for
# whatever only follows from it: another failure, or that nothing came.
Outcome = namedtuple("Outcome", "state value why file line node cause", defaults=(None, "", "", 0, "", None))

LONGEST = 20_000     # Characters of one value that are shown.
AT_ONCE = 16         # Items that `each` works on together.
DEEPEST = 40         # Graphs inside of each other, before we call it endless.
REQUIRED = object()  # Instead of a default.


class Failed(Exception):
    """A node could not do its work. `outcome` says where and why."""

    def __init__(self, outcome):
        super().__init__(f"{outcome.why} ({outcome.file}:{outcome.line})")
        self.outcome = outcome


class Problem(Exception):
    """A mistake in how a graph is wired, in words that need no name of an exception before them."""


def explain(error, file, line, node):
    """The outcome of a node that raised this, with the last place in the user's own files."""
    if isinstance(error, Failed):
        return error.outcome
    if isinstance(error, SyntaxError) and error.filename:
        file, line = error.filename, error.lineno or 1
    else:
        place = error.__traceback__
        while place:
            path = place.tb_frame.f_code.co_filename
            if path.startswith(f"{now.folder.home}/"):
                file, line = path, place.tb_lineno
            place = place.tb_next
    name = "" if isinstance(error, Problem) else type(error).__name__
    said = error.msg if isinstance(error, SyntaxError) else str(error)
    return Outcome("failed", None, ": ".join(filter(None, (name, said))), now.folder.shorten(file), line, node)


def show(value):
    """A value as text for a person."""
    text = value if isinstance(value, str) else repr(value)
    return str(text) if len(text) <= LONGEST else text[:LONGEST] + "…"


class Run:
    """What all nodes of one run share: whom to tell, whether effects are real, and what was pasted."""

    def __init__(self, tell, *, real=False):
        self.listener, self.real = tell, real
        self.changed = threading.Condition(threading.RLock())  # Guards every task, too.
        self.began = time.monotonic()
        self.modules, self.pasted = {}, []
        self.effects = self.ended = 0

    def tell(self, event, **facts):
        with self.changed:
            self.listener({"event": event, "ms": round((time.monotonic() - self.began) * 1000), **facts})

    def read_graph(self, function):
        """The wiring of a function, from the text that it was loaded from."""
        file = function.__code__.co_filename
        if file not in self.modules:
            self.modules[file] = reader.read(now.folder.loaded.get(file) or now.folder.read(file))
        graph = self.modules[file].graphs.get(function.__name__)
        if graph is None:
            raise Problem(f"`{function.__name__}` has to be at the top level of its file to be a graph")
        if isinstance(graph, reader.Refused):
            raise Failed(Outcome("failed", None, graph.why, now.folder.shorten(file), graph.line, function.__name__))
        return graph


class Task:
    """One piece of work in a thread of its own: a node of a graph, or one item of `each`."""

    def __init__(self, run, id, place, work, file="", line=0, *, parts=(), is_shown=True):
        self.run, self.id, self.place, self.work = run, id, place, work
        self.file, self.line, self.is_shown = file, line, is_shown
        self.parts = parts    # The wires that each take one part of what it gives.
        self.outcome = self.thread = self.began = None
        self.ended = 0        # The how-manyth it was to end.
        self.reserved = 0     # How many may still ask for the outcome.
        self.needs = []       # What this one reserved.
        self.interrupts = []  # How to break off what it is doing right now.

    def tell(self, state, **facts):
        if self.is_shown:
            self.run.tell("node", node=self.id, state=state, **facts)

    def start(self):
        with self.run.changed:
            if not self.thread and not self.outcome:
                self.thread = threading.Thread(target=self.do, name=self.id, daemon=True)
                self.thread.start()

    def do(self):
        now.running.set(self)
        try:
            outcome = self.work(self)
        except now.Stopped:
            return
        except BaseException as error:
            outcome = explain(error, self.file, self.line, self.id)
        self.end(outcome)

    def begin(self):
        """Its inputs are here, so from now on the time is its own."""
        with self.run.changed:
            self.check()
            self.began = time.monotonic()
            self.tell("running")
            self.run.changed.notify_all()

    def end(self, outcome, why="not needed any more", **facts):
        run = self.run
        with run.changed:
            if self.outcome:
                return
            run.ended += 1
            self.outcome, self.ended = outcome, run.ended
            took = round((time.monotonic() - self.began) * 1000) if self.began else 0
            if outcome.state == "value":
                facts["value"] = show(outcome.value)
                if self.parts:
                    facts["parts"] = {name: None if part is None else show(part)
                                      for name, part in zip(self.parts, outcome.value)}
            if outcome.state == "failed":
                facts |= dict(file=outcome.file, line=outcome.line)
            self.tell(outcome.state, why=outcome.why, took=took, **facts)
            run.changed.notify_all()
            for task in [*self.needs]:
                self.release(task, why)

    def check(self):
        if self.outcome:
            raise now.Stopped

    def reserve(self, task):
        with self.run.changed:
            self.check()
            task.reserved += 1
            self.needs.append(task)

    def release(self, task, why):
        """This one has no more use for the other, which is stopped if that was the last one."""
        with self.run.changed:
            if task in self.needs:
                self.needs.remove(task)
                task.reserved -= 1
                if not task.reserved:
                    task.stop(why)

    def stop(self, why):
        with self.run.changed:
            if not self.outcome:
                self.end(Outcome("cancelled", why=why) if self.thread else Outcome("idle", why="was not needed"), why)
                for interrupt in [*self.interrupts]:
                    interrupt()

    def wait(self, is_ready, until=None):
        """Wait in this task's own thread. False if the time is up before."""
        changed = self.run.changed
        with changed:
            while True:
                self.check()
                if is_ready():
                    return True
                left = None if until is None else until - time.monotonic()
                if left is not None and left <= 0:
                    return False
                changed.wait(left)

    # What the library asks for while the node is at work ---------------------------------

    def perform(self, function, values, named):
        """Carry out an effect, or only say what it would do."""
        run = self.run
        self.check()
        words, *others = [*values, *named.values()] or [""]
        text = library.as_text(words)
        if run.real:
            result = function(*values, **named)
        with run.changed:
            self.check()
            run.effects += 1
            if function is library.paste.__wrapped__:  # Handed over together, when the run is over.
                run.pasted.append((self.place, run.effects, text))
            run.tell("effect", node=self.id, name=function.__name__, value=show(text), held=not run.real,
                     others=[show(other) for other in others])
        return result if run.real else None

    def each(self, function, items):
        def work(item, task):
            task.begin()
            return conclude(settle(function(item)), [item], "")

        parts = [Task(self.run, f"{self.id}[{number}]", (*self.place, number), partial(work, item), self.file,
                      self.line, is_shown=False) for number, item in enumerate(items, 1)]
        for part in parts:
            self.reserve(part)
        for number, part in enumerate(parts):
            self.wait(lambda: sum(not one.outcome for one in parts[:number]) < AT_ONCE)
            part.start()
        self.wait(lambda: all(part.outcome for part in parts) or find_failure(parts))
        if failed := find_failure(parts):
            raise Failed(failed.outcome)
        return [part.outcome.value for part in parts]


def find_failure(tasks):
    return next((task for task in tasks if task.outcome and task.outcome.state == "failed"), None)


def nothing(why, sources=()):
    """The outcome of what did not run, with the failure behind it if there is one."""
    causes = [one.outcome.cause or one.outcome for one in sources
              if one.outcome and (one.outcome.cause or one.outcome.state == "failed")]
    return Outcome("nothing", why=why, cause=next(iter(causes), None))


# Values ------------------------------------------------------------------------------------


def settle(result):
    """What a function gives in the end, if it is asynchronous or gives its result in pieces."""
    if isinstance(result, CoroutineType):
        return now.wait_for(result)
    return list(result) if isinstance(result, GeneratorType) else result


def dress(value, name, inputs):
    """Give new text its origin, and the data of what it was made from. A value that is only handed on stays."""
    if not isinstance(value, str) or isinstance(value, Value) and value.origin:
        return value
    data = {}
    for given in [*inputs, value]:
        for part in given if isinstance(given, (list, tuple)) else [given]:
            data |= part.data if isinstance(part, Value) else {}
    dressed = Value(value, **data)
    dressed.origin = name
    return dressed


def conclude(result, inputs, name, names=()):
    """The outcome of a function that returned. With `names`, each of them takes one part."""
    if result is None:
        return Outcome("nothing", why="returned nothing")
    if not names:
        return Outcome("value", dress(result, name, inputs))
    if isinstance(result, str) or not isinstance(result, (tuple, list)):
        raise Problem(f"has to return {len(names)} values for {', '.join(names)}, not {show(result)[:60]}")
    if len(result) != len(names):
        raise Problem(f"returned {len(result)} values for {len(names)} names: {', '.join(names)}")
    parts = tuple(dress(part, name, inputs) for part, name in zip(result, names))
    if all(part is None for part in parts):
        return Outcome("nothing", why="returned nothing")
    return Outcome("value", parts)


# Calls -------------------------------------------------------------------------------------


def find_parameters(function):
    """Each parameter of a function: (name, kind as in reader.Parameter, default). None if Python does not know."""
    function = getattr(function, "__wrapped__", function)
    if not isinstance(function, FunctionType):
        import inspect  # Slow to load, and seldom needed.
        kinds = "positional", "plain", "rest", "named", "others"
        try:
            return [(name, kinds[one.kind], REQUIRED if one.default is one.empty else one.default)
                    for name, one in inspect.signature(function).parameters.items()]
        except (TypeError, ValueError):
            return None
    code = function.__code__
    plain, named = code.co_varnames[:code.co_argcount], code.co_kwonlyargcount
    names = code.co_varnames[code.co_argcount:]
    defaults = (REQUIRED,) * (len(plain) - len(function.__defaults__ or ())) + (function.__defaults__ or ())
    found = [(name, "positional" if index < code.co_posonlyargcount else "plain", default)
             for index, (name, default) in enumerate(zip(plain, defaults))]
    found += [(name, "named", (function.__kwdefaults__ or {}).get(name, REQUIRED)) for name in names[:named]]
    if code.co_flags & 0x04:
        found.append((names[named], "rest", REQUIRED))
    if code.co_flags & 0x08:
        found.append((names[named + bool(code.co_flags & 0x04)], "others", REQUIRED))
    return found


def fill(function, inputs):
    """Prepare a call from (argument, outcome, name). Gives its values and named values, or why there is no call.

    An input that brought nothing takes its default. Without a default, the function is not called.
    """
    missing = next((name for _, outcome, name in inputs if outcome.state != "value"), None)
    needs_to_know = missing or not inputs or isinstance(getattr(function, "__wrapped__", function), FunctionType)
    parameters = needs_to_know and find_parameters(function) or []
    plain = [name for name, kind, _ in parameters if kind in ("positional", "plain")]
    kinds = {kind for _, kind, _ in parameters}
    defaults = {name: default for name, kind, default in parameters if kind not in reader.REST}
    values, named, filled, dropped, has_spread = [], {}, set(), 0, False
    for argument, outcome, name in inputs:
        is_here = outcome.state == "value"
        if argument.kind.startswith("spread"):
            has_spread = True
            if not is_here:
                return f"did not run: `{name}` is nothing"
            if argument.kind == "spread":
                values.extend(outcome.value)
            else:
                named.update(outcome.value)
            continue
        if argument.kind == "at":
            slot = plain[argument.key] if argument.key < len(plain) and not has_spread else None
        else:
            slot = argument.key
        filled.add(slot)
        if is_here and argument.kind == "at":
            values.append(outcome.value)
        elif is_here:
            named[argument.key] = outcome.value
        elif defaults.get(slot, REQUIRED) is not REQUIRED:
            if argument.kind == "at":
                values.append(defaults[slot])
        elif argument.kind == "at" and slot is None and "rest" in kinds:
            dropped += 1  # One of *these, which are as many as came.
        elif argument.kind == "at" or slot in defaults or "others" not in kinds:
            return f"did not run: `{name}` is nothing"
    if dropped and len(values) <= len(plain):
        return "did not run: nothing came"
    open_ones = [name for name, default in defaults.items() if default is REQUIRED and name not in filled]
    if open_ones and not has_spread:
        return f"`{open_ones[0]}` is not connected"
    return values, named


# Graphs ------------------------------------------------------------------------------------


class Coming:
    """What one input waits for: a wire, or a setting that is known at once."""

    def __init__(self, name, task=None, slot=None, outcome=None):
        self.name, self.task, self.slot, self.known = name, task, slot, outcome

    @property
    def outcome(self):
        whole = self.known or self.task.outcome
        if not whole or whole.state != "value" or self.slot is None or self.known:
            return whole
        part = whole.value[self.slot]
        return Outcome("value", part) if part is not None else Outcome("nothing", why="nothing went this way")

    @property
    def ended(self):
        return self.task.ended if self.task else 0

    def is_useful(self):
        """For `or` and `first`: something came, and it is not empty."""
        return bool(self.outcome and self.outcome.state == "value" and self.outcome.value)

    def describe(self):
        states = {"value": "is empty", "nothing": "is nothing", "failed": "failed"}
        return f"`{self.name}` {states.get(self.outcome.state, self.outcome.state)}"


class Flow:
    """One graph at work, on behalf of a task."""

    def __init__(self, task, function, values, named):
        if task.id.count("/") > DEEPEST:
            raise Problem(f"`{function.__name__}` calls itself without end")
        self.task, self.run, self.names = task, task.run, function.__globals__
        self.file = function.__code__.co_filename
        self.graph = task.run.read_graph(function)
        self.tasks = {}
        prefix = f"{task.id}/" if task.id else ""
        for place, node in enumerate(self.graph.nodes.values()):
            self.tasks[node.id] = Task(self.run, prefix + node.id, (*task.place, place), partial(self.work_on, node),
                                       self.file, node.line, parts=node.names if node.unpacks else ())
        for node in self.graph.nodes.values():
            for argument in node.arguments:
                if argument.node is not None:
                    self.tasks[node.id].reserve(self.tasks[argument.node])
        for id in self.graph.sinks:
            task.reserve(self.tasks[id])
        for name, value in self.bind(function, values, named).items():
            given = Outcome("nothing", why="not given") if value is None else Outcome("value", dress(value, name, ()))
            self.tasks[name].end(given)

    def bind(self, function, values, named):
        """What each input of the graph gets, as in a call of any function."""
        parameters = [(name, default) for name, _, default in find_parameters(function)]
        given = dict(zip((name for name, _ in parameters), values)) | named
        extra = len(values) > len(parameters) or [name for name in named if name not in dict(parameters)]
        absent = [name for name, default in parameters if name not in given and default is REQUIRED]
        if extra or absent:
            raise TypeError(f"{function.__name__}() takes {', '.join(dict(parameters)) or 'no inputs'}")
        return {name: given.get(name, default) for name, default in parameters}

    def finish(self):
        """Let everything run that somebody needs, and give what the graph returns."""
        sinks = [self.tasks[id] for id in self.graph.sinks]
        for sink in sinks:
            sink.start()
        self.task.wait(lambda: all(sink.outcome for sink in sinks))
        failed = find_failure(sinks)
        if failed:
            return self.follow(failed.outcome, failed.id)
        returned = self.tasks.get("return")
        if returned and returned.outcome.state == "value":
            return returned.outcome
        return nothing(returned.outcome.why if returned else "the graph returns nothing", sinks)

    def follow(self, failure, name):
        """The same failure, one node further on."""
        return failure._replace(why=f"did not run: `{name}` failed", cause=failure.cause or failure)

    # Inputs -------------------------------------------------------------------------------

    def evaluate(self, expression):
        return eval(compile(ast.Expression(expression), self.file, "eval", dont_inherit=True), self.names)

    def expect(self, argument):
        """Start what an input comes from."""
        if argument.node is None:
            return Coming(argument.text, outcome=Outcome("value", self.evaluate(argument.code)))
        self.tasks[argument.node].start()
        name = self.graph.find_wire(argument.node, argument.slot) or argument.node
        return Coming(name, self.tasks[argument.node], argument.slot)

    def collect(self, node, task):
        """Wait for all inputs, or for the first one that failed."""
        coming = [self.expect(argument) for argument in node.arguments]

        def find_failed():
            return next((one for one in coming if one.outcome and one.outcome.state == "failed"), None)

        task.wait(lambda: all(one.outcome for one in coming) or find_failed())
        if failed := find_failed():
            raise Failed(self.follow(failed.outcome, failed.name))
        return coming

    # Nodes --------------------------------------------------------------------------------

    def work_on(self, node, task):
        work = {"call": self.call, "or": self.choose, "list": self.gather, "expression": self.calculate,
                "return": self.give_back}
        return work[node.kind](node, task)

    def call(self, node, task):
        function = self.evaluate(node.code)
        is_plain = not any(argument.kind.startswith("spread") for argument in node.arguments)
        if function is library.first and is_plain:
            return self.race(node, task)
        if function is library.within and is_plain:
            return self.limit(node, task)
        coming = self.collect(node, task)
        task.begin()
        call = fill(function, [(argument, one.outcome, one.name) for argument, one in zip(node.arguments, coming)])
        if isinstance(call, str):
            return nothing(call, coming)
        inputs = [one.outcome.value for one in coming]
        name = next(iter(node.names), node.title)
        if hasattr(function, "wiring"):
            outcome = Flow(task, function.wiring, *call).finish()
            if outcome.state != "value":
                return outcome
            result = outcome.value
            if isinstance(result, Value) and not any(result is given for given in inputs):
                result = Value(result, **result.data)  # Outside of that graph, all of it is one node.
        else:
            result = settle(function(*call[0], **call[1]))
        return conclude(result, inputs, name, node.names if node.unpacks else ())

    def calculate(self, node, task):
        coming = self.collect(node, task)
        for one in coming:
            if one.outcome.state != "value":
                return nothing(f"did not run: `{one.name}` is nothing", coming)
        task.begin()
        names = [ast.arg(argument.key, lineno=node.line, col_offset=0) for argument in node.arguments]
        parameters = ast.arguments(posonlyargs=[], args=names, kwonlyargs=[], kw_defaults=[], defaults=[])
        function = self.evaluate(ast.copy_location(ast.Lambda(parameters, node.code), node.code))
        inputs = [one.outcome.value for one in coming]
        name = next(iter(node.names), node.title)
        return conclude(settle(function(*inputs)), inputs, name, node.names if node.unpacks else ())

    def gather(self, node, task):
        """A list of wires holds those that brought something."""
        coming = self.collect(node, task)
        task.begin()
        here = [one.outcome.value for one in coming if one.outcome.state == "value"]
        return Outcome("value", here) if here else nothing("nothing came", coming)

    def give_back(self, node, task):
        coming = self.collect(node, task)
        if not node.unpacks:
            return coming[0].outcome if coming else nothing("the graph returns nothing")
        parts = tuple(one.outcome.value if one.outcome.state == "value" else None for one in coming)
        if all(part is None for part in parts):
            return nothing("nothing came", coming)
        return Outcome("value", parts)

    def pick(self, node, one):
        """The value of one input, handed on."""
        return conclude(one.outcome.value, (), next(iter(node.names), node.title), node.names if node.unpacks else ())

    def choose(self, node, task):
        """`a or b`: the next one starts only when the one before it brought nothing."""
        task.begin()
        tried = []
        for argument in node.arguments:
            one = self.expect(argument)
            task.wait(lambda: one.outcome)
            if one.is_useful():
                return self.pick(node, one)
            tried.append(one)
        if one.outcome.state == "value" and one.outcome.value is not None:
            return self.pick(node, one)  # As in Python, the last one counts even if it is empty.
        return nothing(", ".join(one.describe() for one in tried), tried)

    def race(self, node, task):
        task.begin()
        coming = [self.expect(argument) for argument in node.arguments]
        if not coming:
            return nothing("nothing is connected")
        task.wait(lambda: any(one.is_useful() for one in coming) or all(one.outcome for one in coming))
        useful = [one for one in coming if one.is_useful()]
        if not useful:
            return nothing(", ".join(one.describe() for one in coming), coming)
        winner = min(useful, key=lambda one: one.ended)
        for one in coming:
            if one.task and one.task is not winner.task:
                task.release(one.task, f"`{winner.name}` was first")
        return self.pick(node, winner)

    def limit(self, node, task):
        """`within(x, seconds=4)`: counted from when x has its own inputs, so a slow start costs it no time."""
        given = {("value", "seconds")[argument.key] if argument.kind == "at" else argument.key: argument
                 for argument in node.arguments}
        if "value" not in given:
            return nothing("`value` is not connected")
        task.begin()
        one = self.expect(given["value"])
        seconds = 4
        if "seconds" in given:
            limit = self.expect(given["seconds"])
            task.wait(lambda: limit.outcome)
            seconds = limit.outcome.value if limit.outcome.state == "value" else seconds
        task.wait(lambda: one.outcome or one.task.began)
        if not one.outcome and not task.wait(lambda: one.outcome, one.task.began + seconds):
            why = f"took longer than {seconds} s"
            task.release(one.task, why)
            return nothing(f"`{one.name}` {why}")
        if one.outcome.state != "value":
            return nothing(one.describe(), [one])
        return self.pick(node, one)


# Whole runs --------------------------------------------------------------------------------


def run_graph(function, values, named):
    """Call a graph from ordinary Python code, inside of a node or outside of any run."""
    task = now.running.get()
    if not task:
        task = Task(Run(lambda event: None, real=True), "", (),
                    lambda task: Flow(task, function, values, named).finish(), is_shown=False)
        task.start()
        task.thread.join()
        outcome = task.outcome
    else:
        outcome = Flow(task, function, values, named).finish()
    if outcome.state == "failed":
        raise Failed(outcome.cause or outcome)
    return outcome.value


def run_process(function, words, tell, *, real=False, seconds=None):
    """Run a post-processor on words. Every step goes to `tell`, and so does how it ended."""
    run = Run(tell, real=real)
    wiring = getattr(function, "wiring", None)
    code = getattr(wiring or function, "__code__", None)
    takes_words = [one for one in find_parameters(function) or [("text", "plain", REQUIRED)] if one[1] != "named"]
    given = [dress(str(words), takes_words[0][0], ())] if takes_words else []

    def work(task):
        if wiring:
            return Flow(task, wiring, given, {}).finish()
        task.begin()
        return conclude(settle(function(*given)), given, function.__name__)

    task = Task(run, "" if wiring else function.__name__, (), work, code.co_filename if code else "",
                code.co_firstlineno if code else 0, is_shown=not wiring)
    with run.changed:
        task.start()
        if not run.changed.wait_for(lambda: task.outcome, seconds):
            task.stop(f"stopped after {seconds:g} s")
        outcome = task.outcome
        pasted = "\n".join(text for _, _, text in sorted(run.pasted))
        failure = outcome.cause or outcome if outcome.state in ("failed", "cancelled") else None
        if outcome.state == "nothing" and not run.effects:
            failure = outcome.cause  # `or` and `within` may absorb a failure, but not all of the words.
        state = "failed" if failure else "value" if pasted else "nothing"
        facts = dict(why=failure.why, file=failure.file, line=failure.line, node=failure.node) if failure else {}
        returned = show(outcome.value) if outcome.state == "value" else None
        run.tell("done", state=state, paste=pasted if run.pasted else None, returned=returned, **facts)
