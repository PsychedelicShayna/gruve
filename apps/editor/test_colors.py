"""Colors land on the right letters, follow the text, and can be read."""
import unittest

from .testing import QtCase
from PySide6.QtGui import QColor

from .colors import Palette, find_style
from .drive import wait
from .surface import Surface
from .tokens import TokenColors


def measure_light(color):
    parts = [part / 12.92 if part <= .04045 else ((part + .055) / 1.055) ** 2.4
             for part in (color.redF(), color.greenF(), color.blueF())]
    return .2126 * parts[0] + .7152 * parts[1] + .0722 * parts[2]


def measure_contrast(first, second):
    light, dark = sorted((measure_light(QColor(first)), measure_light(QColor(second))), reverse=True)
    return (light + .05) / (dark + .05)


class SurfaceCase(QtCase):
    def setUp(self):
        self.palette = Palette()
        self.surface = Surface(self.palette)

    def find_colored(self, row):
        """The colored parts of a line, as the text of each and its color."""
        block = self.surface.document().findBlockByNumber(row)
        data = block.text().encode('utf-16-le')
        return [(data[2 * span.start:2 * (span.start + span.length)].decode('utf-16-le'),
                 span.format.foreground().color().name()) for span in block.layout().formats()]


class ColorTests(SurfaceCase):
    def test_every_color_can_be_read(self):
        palette = self.palette
        code = [style.split()[0] for style in palette.syntax.values()]
        pairs = [(text, back) for text in (palette.text, *code)
                 for back in (palette.background, palette.current_line, palette.match)]
        pairs += [(palette.number, palette.background), (palette.accent, palette.background)]
        pairs += [(text, palette.panel) for text in
                  (palette.text, palette.muted, palette.accent, palette.error, palette.warning)]
        pairs += [(palette.on_accent, palette.accent), (palette.selected_text, palette.selection),
                  (palette.on_found, palette.found)]
        for text, back in pairs:
            self.assertGreaterEqual(measure_contrast(text, back), 4.5, (text, back))

    def test_spans_in_bytes_become_colored_letters(self):
        self.surface.load('é = "🪐x"  # end\n"""a\nb"""\n')
        self.surface.syntax.paint(0, 3, [
            [0, 5, 0, 12, 'string'], [0, 14, 0, 19, 'comment.line'], [1, 0, 2, 4, 'string'], [0, 0, 0, 1, 'unknown']])
        string, comment = '#82e6c1', '#9aa9bc'
        self.assertEqual(self.find_colored(0), [('"🪐x"', string), ('# end', comment)])
        self.assertEqual(self.find_colored(1) + self.find_colored(2), [('"""a', string), ('b"""', string)])

    def test_colors_move_with_their_lines(self):
        self.surface.load('one\ntwo\nthree\n')
        self.surface.syntax.paint(0, 3, [[1, 0, 1, 3, 'keyword']])
        self.surface.text.write(0, 0, ['new', 'lines'])
        self.assertEqual([row for row in range(5) if self.find_colored(row)], [3])
        self.surface.text.write(0, 2, [])
        self.assertEqual([row for row in range(3) if self.find_colored(row)], [1])

    def test_rows_of_a_long_change_get_their_colors_again(self):
        """Even those that look the same as before. Qt has dropped what they had."""
        rows, spans = ['one', 'two', 'two', 'two', 'six', ''], [[row, 0, row, 3, 'keyword'] for row in range(5)]
        self.surface.load('\n'.join(rows))
        self.surface.syntax.paint(0, 5, spans)
        self.surface.text.write(0, 5, ['eno', 'two', 'two', 'two', 'xis'])
        self.surface.syntax.paint(0, 5, spans)
        self.assertEqual([row for row in range(5) if not self.find_colored(row)], [])

    def test_colors_move_with_the_letters_of_a_line(self):
        """The new ones can take a moment, and until then nothing should flicker."""
        for new, expected in (
            ('a = "🪐" # end', ['"🪐"', '# end']), ('aé = "🪐" # end', ['"🪐"', '# end']),
            ('a = "🪐x" # end', ['"🪐x"', '# end']),
            ('a = "🪐"x # end', ['"🪐"x', '# end']), ('a = "🪐" # ending', ['"🪐"', '# ending']),
            ('a = "" # end', ['""', '# end']), ('a = nd', ['nd']), ('', []),
        ):
            self.surface.load('a = "🪐" # end\nx\n')
            self.surface.syntax.paint(0, 2, [[0, 4, 0, 10, 'string'], [0, 11, 0, 16, 'comment']])
            self.surface.text.write(0, 1, [new])
            self.assertEqual([part for part, _ in self.find_colored(0)], expected, new)

    def test_coloring_is_no_change_of_the_text(self):
        self.surface.load('one\ntwo\n')
        heard = []
        self.surface.document().contentsChange.connect(lambda *change: heard.append(change))
        self.surface.syntax.paint(0, 2, [[0, 0, 0, 3, 'keyword']])
        self.assertEqual(heard, [])

    def test_a_capture_falls_back_to_what_it_is_a_kind_of(self):
        self.assertEqual(find_style('markup.heading.2', {'markup.heading': 1}), 'markup.heading')
        self.assertEqual(find_style('variable', {'markup': 1}), '')


class TokenColorTests(SurfaceCase):
    """Without Neovim, Python's own tokenizer finds the colors."""

    def setUp(self):
        super().setUp()
        self.colors = TokenColors(self.surface.text, self.surface.syntax)

    def wait(self):
        wait(lambda: not self.colors.pause.isActive() and not self.colors.slice.isActive())

    def test_python(self):
        self.surface.load('def é(a):  # note\n    return f"{a}🪐" if None else 12\n')
        self.colors.turn(True)
        self.wait()
        self.assertEqual([part for part, _ in self.find_colored(0)], ['def', '# note'])
        self.assertEqual([part for part, _ in self.find_colored(1)],
                         ['return', 'f"', '🪐', '"', 'if', 'None', 'else', '12'])

    def test_a_half_written_line_does_not_bleach_the_rest(self):
        self.surface.load('a = 1\nb = 2\nc = 3\n')
        self.colors.turn(True)
        self.wait()
        self.surface.text.write(1, 2, ['b = "half'])
        self.wait()
        self.assertEqual(self.find_colored(2), [('3', '#ffda80')])

    def test_a_long_text_is_done_in_slices(self):
        self.surface.load('value = "text", 12  # note\n' * 4000)
        self.colors.turn(True)
        self.assertFalse(self.find_colored(3999))
        self.wait()
        self.assertEqual(len(self.find_colored(3999)), 3)

    def test_it_stops_when_turned_off(self):
        self.surface.load('a = 1\n')
        self.colors.turn(True)
        self.colors.turn(False)
        self.surface.text.write(0, 1, ['b = 2'])
        self.assertFalse(self.colors.pause.isActive())


if __name__ == '__main__':
    unittest.main()
