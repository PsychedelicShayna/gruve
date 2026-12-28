"""Nodes stand in the order of their wires and never on top of each other."""
import random
import unittest

from gruve.nodes.editor.layout import ACROSS, Item, Wire, arrange, settle


def make(count, wires, pins=None, height=60):
    items = [Item(number, 120, height, (10, 30, 50), (10, 30), (pins or {}).get(number), number == 0)
             for number in range(count)]
    return items, [Wire(source, 0, target, 0) for source, target in wires]


class Layout(unittest.TestCase):
    def check_apart(self, items, places):
        for one in items:
            for other in items:
                if one.id < other.id:
                    (x, y), (u, v) = places[one.id], places[other.id]
                    self.assertFalse(x < u + other.width and u < x + one.width and y < v + other.height
                                     and v < y + one.height, (one.id, other.id, places))

    def test_a_chain_is_a_straight_line(self):
        places, routes = arrange(*make(4, [(0, 1), (1, 2), (2, 3)]))
        self.assertEqual({y for _, y in places.values()}, {0})
        self.assertEqual([x for x, _ in places.values()], [number * (120 + ACROSS) for number in range(4)])
        self.assertEqual(routes, {0: [], 1: [], 2: []})

    def test_a_fan_out_lies_around_its_source(self):
        places, _ = arrange(*make(4, [(0, 1), (0, 2), (0, 3)]))
        self.assertEqual([places[id][1] for id in (1, 2, 3)], [-82, 0, 82])

    def test_a_long_wire_goes_around_what_it_passes(self):
        items, wires = make(4, [(0, 1), (1, 2), (0, 3), (2, 3)])
        places, routes = arrange(items, wires)
        for x, y in routes[2]:
            top = next(top for left, top in places.values() if left == x)
            self.assertFalse(top <= y <= top + 60, (places, routes))

    def test_what_needs_nothing_stands_before_its_user(self):
        places, _ = arrange(*make(4, [(0, 1), (1, 2), (3, 2)]))
        self.assertEqual(places[3][0], places[1][0])

    def test_a_pinned_node_stays_and_the_others_make_way(self):
        items, wires = make(4, [(0, 1), (0, 2), (1, 3), (2, 3)], {3: (200, 5)})
        places, _ = arrange(items, wires)
        self.assertEqual(places[3], (200, 5))
        self.check_apart(items, places)

    def test_a_node_that_is_put_somewhere_moves_nobody_else(self):
        wires = [(0, 1), (0, 2), (1, 3), (2, 3)]
        before, _ = arrange(*make(4, wires))
        after, _ = arrange(*make(5, wires, {4: (300, 400)}))
        self.assertEqual({id: after[id] for id in before}, before)

    def test_whoever_takes_from_a_pinned_node_stands_to_the_right_of_it(self):
        places, _ = arrange(*make(4, [(0, 1), (1, 2), (2, 3)], {1: (400, 90)}))
        self.assertEqual([places[id] for id in (1, 2, 3)],
                         [(400, 90), (520 + ACROSS, 0), (640 + 2 * ACROSS, 0)])

    def test_nothing_ever_overlaps(self):
        chance = random.Random(4)
        for _ in range(200):
            count = chance.randint(1, 14)
            wires = {(chance.randrange(target), target) for target in range(1, count)
                     for _ in range(chance.randint(0, 3))}
            pins = {id: (chance.randint(-200, 900), chance.randint(-200, 400)) for id in range(count)
                    if chance.random() < .1}
            pins = dict([*pins.items()][:1])
            items, wires = make(count, sorted(wires), pins, chance.choice((30, 90)))
            places, _ = arrange(items, wires)
            self.check_apart(items, places)

    def test_wishes_are_kept_where_there_is_room(self):
        self.assertEqual(settle([0, 500], [60, 60]), [0, 500])
        self.assertEqual(settle([10, 10], [60, 60]), [-31, 51])


if __name__ == "__main__":
    unittest.main()
