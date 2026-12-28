import threading
import time
import unittest

from .envelope import Just, Nothing
from .prelude import best, judge, log, notify, paste, tidy, upper, when
from .running import cancelled, now, pause, run
from .wiring import Board, each, first, gather, graph_from, outputs, prefer, queue, race
from .world import Rehearsal


def made(build):
    """A graph from `build(heard)`, which returns the edge that gives the result."""
    board = Board()
    last = build(board.heard, board)
    for placed in board.placed:
        placed.name = None
    return graph_from(board, 'made', last)


def waits_for(gate, text):
    """A node that answers `text` once `gate` is set, or stops when it is cancelled."""
    def node(envelope):
        while not gate.is_set():
            pause(0.005)
        return envelope.with_(text)
    node.__name__ = text
    return node


class GatesTest(unittest.TestCase):
    def setUp(self):
        self.world = Rehearsal(speed=0)
        self.events = []

    def run_graph(self, graph, said='hello'):
        return run(graph, Just(said), self.world, report=self.events.append, limit=10)

    def states(self, take):
        return {name: step.state for name, step in take.steps.items()}

    def test_a_line_of_nodes_runs_in_order_and_keeps_every_value(self):
        take = self.run_graph(made(lambda heard, _: heard | tidy | upper | paste), '  a   b ')
        self.assertEqual([take[name].text for name in ('tidy', 'upper', 'paste')], ['a b', 'A B', 'A B'])
        self.assertEqual(take.result.trail, ('tidy', 'upper', 'paste'))
        self.assertEqual([(e.kind, e.text, e.node) for e in self.world.effects], [('paste', 'A B', 'paste')])

    def test_one_edge_feeds_many_nodes(self):
        def build(heard, _):
            words = heard | tidy
            words | upper
            return words | paste
        take = self.run_graph(made(build))
        self.assertEqual(self.states(take), {'tidy': 'done', 'upper': 'done', 'paste': 'done'})

    def test_after_nothing_no_node_runs(self):
        take = self.run_graph(made(lambda heard, _: heard | when(lambda e: False) | upper | paste))
        self.assertEqual(self.states(take), {'when': 'nothing', 'upper': 'skipped', 'paste': 'skipped'})
        self.assertEqual(take['when'].why, 'did not pass the test')
        self.assertFalse(take.result)
        self.assertEqual(self.world.effects, [])

    def test_a_failing_node_gives_nothing_with_the_reason(self):
        def broken(envelope):
            raise ValueError('no good')
        take = self.run_graph(made(lambda heard, _: heard | broken | paste))
        self.assertEqual(self.states(take), {'broken': 'failed', 'paste': 'skipped'})
        self.assertEqual(take['broken'].why, 'ValueError: no good')
        self.assertIn('no good', take['broken']['traceback'])

    def test_each_runs_for_every_arrival(self):
        def build(heard, _):
            return each(heard | upper, heard | tidy) | paste
        take = self.run_graph(made(build), ' a ')
        self.assertEqual(take.steps['paste'].runs, 2)
        self.assertEqual(sorted(e.text for e in self.world.effects), [' A ', 'a'])

    def test_queue_runs_one_at_a_time(self):
        running, most = [0], [0]

        def slow(envelope):
            running[0] += 1
            most[0] = max(most[0], running[0])
            time.sleep(0.03)
            running[0] -= 1
            return envelope
        take = self.run_graph(made(lambda heard, _: queue(heard | upper, heard | tidy, heard | paste) | slow))
        self.assertEqual((take.steps['slow'].runs, most[0]), (3, 1))

    def test_first_takes_one_and_lets_the_others_finish(self):
        a, b = threading.Event(), threading.Event()

        def build(heard, _):
            late = heard | waits_for(b, 'late')
            late | notify
            return first(heard | waits_for(a, 'early'), late) | paste
        graph = made(build)
        threading.Timer(0.03, a.set).start()
        threading.Timer(0.08, b.set).start()
        take = self.run_graph(graph)
        self.assertEqual(take.result.text, 'early')
        self.assertEqual(self.states(take)['late'], 'done')
        self.assertEqual(take.steps['paste'].runs, 1)

    def test_race_cancels_the_work_behind_the_losers(self):
        a, never = threading.Event(), threading.Event()

        def build(heard, _):
            slow = heard | tidy | waits_for(never, 'slow')
            return race(heard | waits_for(a, 'fast'), slow) | paste
        graph = made(build)
        threading.Timer(0.03, a.set).start()
        take = self.run_graph(graph)
        self.assertEqual(take.result.text, 'fast')
        self.assertEqual(self.states(take), {'fast': 'done', 'tidy': 'done', 'slow': 'cancelled', 'paste': 'done'})
        self.assertLess(take.seconds, 2)
        self.assertIn(('cancel', 'slow'), [(e.kind, e.name) for e in self.events])

    def test_race_does_not_cancel_what_another_node_still_needs(self):
        a, b = threading.Event(), threading.Event()

        def build(heard, _):
            shared = heard | waits_for(b, 'shared')
            shared | notify
            return race(heard | waits_for(a, 'fast'), shared) | paste
        graph = made(build)
        threading.Timer(0.02, a.set).start()
        threading.Timer(0.06, b.set).start()
        take = self.run_graph(graph)
        self.assertEqual(self.states(take)['shared'], 'done')
        self.assertEqual([e.text for e in self.world.effects], ['fast', 'shared'])

    def test_race_skips_a_branch_that_gave_nothing(self):
        take = self.run_graph(made(lambda heard, _: race(heard | when(lambda e: False), heard | upper) | paste))
        self.assertEqual(take.result.text, 'HELLO')

    def test_prefer_takes_the_first_edge_that_brings_something(self):
        a = threading.Event()

        def build(heard, _):
            return prefer(heard | waits_for(a, 'wanted'), heard | upper) | paste
        graph = made(build)
        threading.Timer(0.05, a.set).start()
        self.assertEqual(self.run_graph(graph).result.text, 'wanted')

    def test_prefer_falls_back_when_the_first_edge_brings_nothing(self):
        def broken(envelope):
            raise RuntimeError('provider is down')
        take = self.run_graph(made(lambda heard, _: prefer(heard | broken, heard | upper) | paste))
        self.assertEqual(take.result.text, 'HELLO')

    def test_gather_runs_once_with_every_edge_as_a_part(self):
        def build(heard, _):
            good = heard | (lambda e: e.with_('good', score=0.9))
            poor = heard | (lambda e: e.with_('poor', score=0.2))
            gone = heard | when(lambda e: False)
            return gather(poor, good, gone) | best | paste
        take = self.run_graph(made(build))
        parts = take.steps['best'].outputs
        self.assertEqual(take.result.text, 'good')
        self.assertEqual(len(parts), 1)
        self.assertEqual(take.steps['best'].runs, 1)

    def test_gather_tells_which_edges_brought_nothing(self):
        seen = []

        def look(envelope):
            seen.extend(envelope.parts)
            return envelope
        self.run_graph(made(lambda heard, _: gather(heard | upper, heard | when(lambda e: False)) | look))
        self.assertEqual([(part.is_just, part.origin) for part in seen], [(True, 'upper'), (False, 'when')])

    def test_judge_sends_the_envelope_out_of_one_output(self):
        def build(heard, _):
            kind = heard | judge('What is this?', ('prose', 'command'))
            kind.command | notify
            return kind.prose | paste
        take = self.run_graph(made(build), 'open the editor')
        self.assertEqual(self.states(take), {'judge': 'done', 'notify': 'done', 'paste': 'skipped'})
        self.assertEqual(take['judge']['label'], 'command')

    def test_a_node_can_send_copies_out_of_several_outputs(self):
        @outputs('page', 'file', 'voice')
        def spread(envelope):
            return envelope.to('page', 'file')

        def build(heard, _):
            sent = heard | spread
            sent.page | paste
            sent.file | log('notes')
            sent.voice | notify
        take = self.run_graph(made(build))
        self.assertEqual(self.states(take), {'spread': 'done', 'paste': 'done', 'log': 'done', 'notify': 'skipped'})

    def test_an_output_that_does_not_exist_is_a_failure(self):
        @outputs('yes')
        def wrong(envelope):
            return envelope.to('maybe')
        take = self.run_graph(made(lambda heard, _: heard | wrong))
        self.assertEqual(take['wrong'].why, "ValueError: wrong has no output named 'maybe'")

    def test_an_unwired_node_never_runs(self):
        take = self.run_graph(made(lambda heard, board: (board.unwired | upper, heard | paste)[1]))
        self.assertEqual(self.states(take), {'upper': 'skipped', 'paste': 'done'})

    def test_nothing_heard_runs_nothing(self):
        take = run(made(lambda heard, _: heard | paste), Nothing('silence'), self.world)
        self.assertEqual(self.states(take), {'paste': 'skipped'})

    def test_a_graph_runs_as_a_node_in_the_same_world(self):
        inner = made(lambda heard, _: heard | tidy | paste)
        inner.name = 'inner'
        take = self.run_graph(made(lambda heard, _: heard | inner | upper), ' a  b ')
        self.assertEqual(take.result.text, 'A B')
        self.assertEqual([e.text for e in self.world.effects], ['a b'])
        self.assertEqual(take.steps['inner'].inside[0]['tidy'].text, 'a b')
        self.assertIn(('done', 'tidy', ('inner',)), [(e.kind, e.name, e.path) for e in self.events])

    def test_stopping_cancels_every_node(self):
        never, stop = threading.Event(), threading.Event()
        graph = made(lambda heard, _: heard | waits_for(never, 'slow') | paste)
        threading.Timer(0.03, stop.set).start()
        take = run(graph, Just('a'), self.world, stopped=stop.is_set)
        self.assertEqual(self.states(take), {'slow': 'cancelled', 'paste': 'skipped'})

    def test_nothing_starts_after_a_stop(self):
        """A fallback that already has its envelope must not run because the stop closed the edge
        it preferred. With a real world that would paste after Stop was pressed."""
        never, stop = threading.Event(), threading.Event()

        def build(heard, _):
            words = heard | tidy
            return prefer(words | waits_for(never, 'slow'), words) | paste
        threading.Timer(0.03, stop.set).start()
        take = run(made(build), Just('a'), self.world, stopped=stop.is_set)
        self.assertEqual(self.states(take), {'tidy': 'done', 'slow': 'cancelled', 'paste': 'skipped'})
        self.assertEqual(self.world.effects, [])

    def test_a_run_that_takes_too_long_is_cancelled(self):
        never = threading.Event()
        take = run(made(lambda heard, _: heard | waits_for(never, 'slow')), Just('a'), self.world, limit=0.05)
        self.assertEqual(self.states(take), {'slow': 'cancelled'})

    def test_a_node_can_ask_whether_it_is_still_wanted(self):
        self.assertFalse(cancelled())
        self.assertEqual(now().world.speed, 0)


class RehearsalTest(unittest.TestCase):
    def test_a_judge_can_be_told_its_answer(self):
        graph = made(lambda heard, _: heard | judge('What is this?', ('prose', 'command')))
        take = run(graph, Just('open it'), Rehearsal(speed=0, answers={'judge': 'prose'}))
        self.assertEqual(take.result['label'], 'prose')

    def test_models_take_their_time_and_the_faster_one_wins(self):
        from .prelude import Model, rewrite

        def build(heard, _):
            return race(heard | rewrite(Model('openai/gpt-6.3-astra')),
                        heard | rewrite(Model('openai/gpt-6-luna'))) | paste
        take = run(made(build), Just('um it works'), Rehearsal(speed=0.05))
        self.assertEqual((take.result.text, take.result['model']), ('It works.', 'openai/gpt-6-luna'))
