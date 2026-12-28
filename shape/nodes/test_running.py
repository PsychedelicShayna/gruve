"""What runs, what stops, and what never starts."""
import functools
import http.client
import socket
import tempfile
import threading
import time
from pathlib import Path
import unittest
from unittest.mock import patch

from ...core.process import birth
from . import Envelope, Out, around, ask, choose, compose, node, note, pause, paste, copy, append
from . import command, each, every, first, prefer, queue, within, join, show, split, trim, swap, unstumble, Model
from .running import LetGo, run as run_node
from .world import World

started, stopped, together = [], [], []
lock = threading.Lock()


def run(function, *args, **options):
    for record in started, stopped, together:
        record.clear()
    events = []
    outcome = run_node(function, *args, world=World(does=False, asks=False), tell=events.append, **options)
    outcome.states = {
        event['at']: event['is'] for event in events if event['is'] not in ('act', 'took', 'gave', 'made', 'running')
    }
    outcome.events = events
    return outcome


@node
def fast(said):
    return f'fast {said}'


@node
def slow(said, seconds=5.0):
    started.append('slow')
    try:
        pause(seconds)
    except LetGo:
        stopped.append('slow')
        raise
    return f'slow {said}'


@node
def busy(said):
    """Never waits for anything that could be interrupted politely."""
    try:
        while True:
            sum(range(1000))
    except LetGo:
        stopped.append('busy')
        raise


@node
def broken(said):
    return said.nonsense


@node
def silent(said):
    return None


@node(out=('low', 'high'))
def size(said):
    return Out(low=said) if len(said) < 5 else Out(high=said)


@node(out=('one', 'two', 'three'))
def copies(said):
    return Out(one=f'{said}1', three=f'{said}3')


@node
def crowd(said):
    with lock:
        together.append(1)
        most = len(together)
    pause(.05)
    with lock:
        together.pop()
    return f'{said}{most}'


@node
def race(said):
    return (a := slow(said), b := busy(said), c := fast(said), paste(first(a, b, c)))[-1]


@node
def branch(said):
    return (way := size(said), low := fast(way.low), high := trim(way.high), paste(low), copy(high))[-1]


@node
def ways(said):
    return (way := copies(said), paste(way.one), copy(way.two), append(way.three))[-1]


@node
def safety(said):
    return (a := broken(said), b := silent(a), c := silent(said), paste(prefer(b, c, said)))[-1]


@node
def lazy(said):
    return (a := fast(said), b := slow(said), prefer(a, b))[-1]


@node
def limited(said):
    return (a := slow(said), b := within(a, seconds=.05), prefer(b, said))[-1]


@node
def inner(said):
    return (a := slow(said, seconds=.05), copy(a), b := busy(said), first(a, b))[-1]


@node
def outer(said):
    return (a := inner(said), b := fast(said), first(a, b))[-1]


@node
def many(said):
    return (lines := split(said), said_by := crowd(each(lines)), join(every(said_by), between=','))[-1]


@node
def one_by_one(said):
    return (lines := split(said), said_by := crowd(queue(lines)), join(every(said_by), between=','))[-1]


@node
def uneven(said, wait=0.0):
    pause(.15 if said == 'a' else 0)
    return said


@node
def in_order(said):
    return (lines := split(said), later := uneven(each(lines)), join(every(later), between=''))[-1]


@node
def pair(left, right):
    return f'{left}+{right}'


@node
def paired(said):
    return (lines := split(said), pair(lines, trim(said)) | paste)[-1]


@node
def half_wired(said):
    return (a := pair(said), paste(first(a, said)))[-1]


@node
def about(said: Envelope):
    return f'{said.source} {said.facts["sure"]} {[item.source for item in said.history()]}'


@node
def sure(said):
    note(sure=.9)
    return said


@node
def told(said):
    return (a := sure(said), b := about(a), b)[-1]


@node
def last_is_out(said):
    return (a := trim(said), Out(kept=a, raw=said))[-1]


@node(out=('low', 'high'))
def way(said):
    return choose(said, 'Which way?', low='This one', high='That one')


@node
def chosen(said):
    return (w := way(said), a := around(w.low, before='low '), b := around(w.high, before='high '), first(a, b))[-1]


@node
def noted(said):
    return append(said)


@node
def half_silent(said):
    return (a := silent(said), append(said), a)[-1]


@node
def kept_but_broken(said):
    return (a := broken(said), append(said), trim(a))[-1]


@node
def deep(said):
    return (a := kept_but_broken(said), trim(a))[-1]


@node
def unwired(said):
    return (a := pair(said), trim(a))[-1]


@node
def noted_anyway(said):
    return (a := broken(said), append(prefer(a, said)))[-1]


@node
def later(said):
    pause(.3)
    return f'own {said}'


@node
def either(said, run='true'):
    return (a := command(said, run=run), b := later(said), first(a, b))[-1]


class Running(unittest.TestCase):
    def test_a_node_is_still_a_function(self):
        self.assertEqual(trim('  a  '), 'a')
        self.assertEqual(compose(trim, functools.partial(swap, words='cash: cache'))(' the cash '), 'the cache')
        self.assertEqual(safety('words'), None)
        self.assertEqual(lazy('x'), 'fast x')

    def test_the_first_wins_and_the_others_stop(self):
        began = time.monotonic()
        outcome = run(race, 'x')
        self.assertLess(time.monotonic() - began, 2)
        self.assertEqual(outcome.acts, [('paste', 'fast x')])
        self.assertEqual(outcome.states['c'], 'done')
        self.assertLessEqual({outcome.states['a'], outcome.states['b']}, {'let go', 'not needed'})
        self.assertEqual([name for name in stopped if name == 'slow'], started)
        self.assertEqual(outcome.failures, [])

    def test_or_is_one_way_and_and_is_several(self):
        self.assertEqual(run(branch, 'tiny').acts, [('paste', 'fast tiny')])
        outcome = run(branch, 'larger')
        self.assertEqual((outcome.acts, outcome.states['low'], outcome.states['paste']),
                         ([('copy', 'larger')], 'not reached', 'not reached'))
        self.assertEqual(sorted(run(ways, 'x').acts), [('append', 'x3'), ('paste', 'x1')])

    def test_words_survive_a_failure(self):
        outcome = run(safety, 'mine')
        self.assertEqual(outcome.acts, [('paste', 'mine')])
        self.assertIn("AttributeError: 'str' object has no attribute 'nonsense'", outcome.failures[0][1])

    def test_what_nobody_needs_never_starts(self):
        outcome = run(lazy, 'x')
        self.assertEqual((outcome.value, started, outcome.states['b']), ('fast x', [], 'not needed'))

    def test_a_time_limit(self):
        outcome = run(limited, 'x')
        self.assertEqual((outcome.value, stopped, outcome.states['a']), ('x', ['slow'], 'let go'))

    def test_inside_a_node_only_what_nobody_wants_stops(self):
        outcome = run(outer, 'x')
        self.assertEqual(outcome.value, 'fast x')
        self.assertEqual(outcome.acts, [('copy', 'slow x')])  # Its own act still happens.
        self.assertEqual(outcome.states['a/a'], 'done')
        self.assertIn(outcome.states['a/b'], ('let go', 'not needed'))  # It may not have started yet.

    def test_each_runs_side_by_side_and_queue_one_at_a_time(self):
        self.assertIn('3', ''.join(run(many, 'a\nb\nc').value))
        self.assertEqual(run(one_by_one, 'a\nb\nc').value, 'a1,b1,c1')

    def test_every_keeps_the_order_that_was_spoken(self):
        self.assertEqual(run(in_order, 'a\nb\nc').value, 'abc')

    def test_two_inputs_go_together(self):
        self.assertEqual(run(paired, 'a\nb').acts, [('paste', 'a+a\nb'), ('paste', 'b+a\nb')])

    def test_a_node_without_its_wire_waits_and_harms_nothing(self):
        outcome = run(half_wired, 'x')
        self.assertEqual((outcome.acts, outcome.states['a']), ([('paste', 'x')], 'unwired'))

    def test_an_envelope_tells_where_it_was(self):
        self.assertEqual(run(told, 'x').value, "a 0.9 ['a', '']")

    def test_outputs_of_a_drawing_have_names(self):
        outcome = run(last_is_out, ' x ')
        self.assertEqual({pin: items[0].value for pin, items in outcome.values.items()}, {'kept': 'x', 'raw': ' x '})

    def test_words_pass_by_a_model_that_is_not_asked(self):
        self.assertEqual(run(ask, 'um so I I think').value, 'um so I I think')
        outcome = run(chosen, 'any words')
        self.assertEqual((outcome.value, outcome.states['a']), ('low any words', 'done'))

    def test_words_without_stumbles(self):
        self.assertEqual(unstumble('um hello hello there'), 'Hello there.')

    def test_the_words_for_the_window_are_what_was_pasted_and_what_came_out(self):
        self.assertEqual(run(paired, 'a\nb').words, 'a+a\nb\nb+a\nb')
        self.assertEqual(run(lazy, 'x').words, 'fast x')
        self.assertEqual(run(ways, 'x').words, 'x1')


class Losing(unittest.TestCase):
    """Whoever started a run has to know whether to keep the words."""

    def test_nothing_was_meant_to_come_out(self):
        for function in silent, noted, half_silent:
            outcome = run(function, 'x')
            self.assertEqual((outcome.words, outcome.problem), ('', ''), function)

    def test_a_failure_on_the_way_to_the_end(self):
        for function in broken, kept_but_broken, deep:
            outcome = run(function, 'x')
            self.assertEqual(outcome.words, '')
            self.assertIn("no attribute 'nonsense'", outcome.problem, function)
        self.assertIn('waits for a wire', run(unwired, 'x').problem)

    def test_a_failure_that_was_dealt_with(self):
        self.assertEqual(run(safety, 'mine').problem, '')
        self.assertEqual(run(noted_anyway, 'mine').problem, '')


class Programs(unittest.TestCase):
    """The command node, on small programs that every computer has."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.home = Path(folder.name)

    def run_line(self, line, said='b\na', function=command):
        return run_node(function, said, world=World(self.home, does=False), run=line)

    def test_it_passes_on_what_a_program_prints(self):
        self.assertEqual(self.run_line('sort').value, 'a\nb')
        self.assertEqual(self.run_line('pwd').value, str(self.home.resolve()))
        self.assertEqual(self.run_line('cat > kept.txt').words, '')
        self.assertEqual((self.home / 'kept.txt').read_text(), 'b\na')

    def test_it_says_what_the_program_complained_about(self):
        self.assertIn('no such luck', self.run_line('echo no such luck >&2; exit 3').problem)
        self.assertIn('`exit 3` ended with 3', self.run_line('exit 3').problem)

    def test_a_program_that_nobody_waits_for_is_ended(self):
        for line in 'sleep 30 & echo $! > number; wait', 'sleep 30 & echo $! > number':  # The shell may be gone first.
            began = time.monotonic()
            outcome = self.run_line(line, 'x', either)
            self.assertEqual(outcome.value, 'own x')
            self.assertLess(time.monotonic() - began, 5)
            number = int((self.home / 'number').read_text())
            for _ in range(100):
                if birth(number) is None:
                    break
                time.sleep(.02)
            else:
                self.fail('it is still running')


class Leaving(unittest.TestCase):
    def test_an_act_happens_only_where_it_may(self):
        with tempfile.TemporaryDirectory() as home:
            outcome = run_node(append, 'x', world=World(home, does=False), file='notes.md')
            self.assertEqual((outcome.acts, list(Path(home).iterdir())), ([('append', 'x')], []))
            run_node(append, 'x', world=World(home), file='notes.md')
            self.assertEqual((Path(home) / 'notes.md').read_text(), 'x\n')

    def test_an_act_that_fails_was_not_done(self):
        with patch('gruve.shape.nodes.world.subprocess.run', side_effect=OSError('no such program')):
            outcome = run_node(show, 'x', world=World())
        self.assertEqual((outcome.acts, outcome.problem), ([], 'no such program'))

    def test_losing_a_race_ends_a_real_request(self):
        """A server here stands in for a model that never answers. Its connection has to close at once."""
        server = socket.create_server(('127.0.0.1', 0))
        self.addCleanup(server.close)
        heard = {}

        def serve():
            connection = server.accept()[0]
            with connection:
                connection.settimeout(10)
                heard['asked'] = time.monotonic()
                while connection.recv(4096):
                    pass
                heard['closed'] = time.monotonic()

        def clean(text, on_connect, **options):
            connection = http.client.HTTPConnection('127.0.0.1', server.getsockname()[1], timeout=10)
            connection.connect()
            on_connect(connection)
            connection.request('POST', '/', text)
            return connection.getresponse().read().decode()

        @node
        def after_a_moment(said):
            pause(.4)
            return f'own {said}'

        @node
        def race(said):
            return (
                asked := ask(said),
                own := after_a_moment(said),
                first(asked, own),
            )[-1]

        thread = threading.Thread(target=serve, daemon=True)
        thread.start()
        with tempfile.TemporaryDirectory() as home, patch('gruve.shape.filters.cleanup.clean', clean):
            outcome = run_node(race, 'words', world=World(home))
        thread.join(5)
        self.assertEqual(outcome.value, 'own words')
        self.assertLess(heard['closed'] - heard['asked'], 3)

    def test_a_model_knows_its_provider(self):
        self.assertEqual(Model('gpt-6-luna').provider, 'openai')
        with self.assertRaisesRegex(ValueError, 'Say which provider'):
            Model('something-new')


if __name__ == '__main__':
    unittest.main()
