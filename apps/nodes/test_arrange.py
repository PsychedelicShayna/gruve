"""Where parts are put, and how wires get past them."""
import unittest

from .arrange import arrange, find_columns, find_gap, find_lane

SIZE = 100, 60


class ArrangeTests(unittest.TestCase):
    def test_every_wire_goes_to_the_right(self):
        wires = [('in', 'a'), ('a', 'b'), ('a', 'c'), ('b', 'd'), ('c', 'd'), ('in', 'd')]
        places = arrange(dict.fromkeys(('in', 'a', 'b', 'c', 'd'), SIZE), wires)
        for start, end in wires:
            self.assertLess(places[start][0] + SIZE[0], places[end][0])

    def test_nothing_covers_anything(self):
        ids = [str(number) for number in range(24)]
        wires = [(ids[number // 3], ids[number]) for number in range(1, 24)]
        places = list(arrange(dict.fromkeys(ids, SIZE), wires).values())
        for number, (x, y) in enumerate(places):
            for left, top in places[:number]:
                self.assertTrue(abs(x - left) >= SIZE[0] or abs(y - top) >= SIZE[1])

    def test_a_part_that_nothing_leads_to_stands_near_what_needs_it(self):
        columns = find_columns(['in', 'a', 'b', 'c', 'alone'], [('in', 'a'), ('a', 'b'), ('b', 'c'), ('alone', 'c')])
        self.assertEqual(columns['alone'], 2)

    def test_a_circle_of_wires_ends(self):
        self.assertEqual(set(arrange({'a': SIZE, 'b': SIZE}, [('a', 'b'), ('b', 'a')])), {'a', 'b'})

    def test_a_gap_is_found_below(self):
        x, y = find_gap((0, 0), SIZE, [(0, 0, *SIZE), (0, 90, *SIZE)])
        self.assertEqual(x, 0)
        self.assertGreaterEqual(y, 166)

    def test_a_wire_goes_around_what_is_in_its_way(self):
        straight = [(step * 10, 0) for step in range(41)]
        self.assertIsNone(find_lane(straight, [(100, 50, 200, 90)]))
        left, right, y = find_lane(straight, [(100, -20, 200, 90)])
        self.assertLess(y, -20)
        self.assertTrue(left < 100 and right > 200)
        # Above is taken too, and below is nearer than going above both.
        _, _, y = find_lane(straight, [(100, -20, 200, 30), (100, -200, 200, -25)])
        self.assertGreater(y, 30)


if __name__ == '__main__':
    unittest.main()
