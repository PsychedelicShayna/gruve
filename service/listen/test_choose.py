"""The list of routes in a terminal, with a stand-in for the terminal."""
import unittest
from unittest.mock import patch

from . import choose, routes


class Screen:
    def __init__(self, height, width):
        self.size, self.lines = (height, width), {}

    def getmaxyx(self):
        return self.size

    def addnstr(self, row, column, text, length, attribute=0):
        assert 0 <= row < self.size[0], row
        self.lines[row] = text[:length]

    def erase(self):
        self.lines = {}

    def refresh(self):
        pass


class DrawTests(unittest.TestCase):
    def test_the_marked_route_is_visible_at_every_height(self):
        choices = routes.route_choices()
        with patch.object(choose, 'current_choice_text', return_value=''):
            for height in (5, 6, 12, 24, 400):
                for index, choice in enumerate(choices):
                    screen = Screen(height, 100)
                    choose.draw(screen, choices, index)
                    self.assertEqual([line for line in screen.lines.values() if line.startswith('> ')],
                                     [f'> {choice.route.name} / {choice.label}'[:99]], (height, index))

    def test_a_long_enough_terminal_shows_everything_from_the_top(self):
        choices = routes.route_choices()
        screen = Screen(400, 100)
        with patch.object(choose, 'current_choice_text', return_value=''):
            choose.draw(screen, choices, len(choices) - 1)
        self.assertEqual(screen.lines[3], choices[0].route.group)


if __name__ == '__main__':
    unittest.main()
