"""Reading a tuple as a drawing, and changing it without disturbing the rest of the text."""
import ast
import unittest

from .tuples import (CannotDraw, End, Socket, add_part, connect, disconnect, find_free_name, find_functions,
                     free_name, group_parts, name_wire, read_drawing, read_face, remove_parts, rename_part,
                     reorder_ends, set_rule, set_value, write_drawing)

LIBRARY = '''
@node(makes='trimmed')
def trim(said): return said
@node(makes='answer')
def ask(said, rules='', model=None): return said
@node(out=('easy', 'hard'))
def sort(said): return said
@node
def paste(said, keys='v') -> None: ...
@node
def compare(old, new): return new
@rule
def first(*wires): ...
@rule
def within(*wires, seconds=4): ...
'''
SOURCE = '''"""A file with other things in it."""
from gruve import *

BEFORE = 1  # stays


@node
def tidy(said, strong=Model('x')):
    """What it does.

    More about it.
    """
    return (
        # which way
        kind := sort(said),
        quick := trim(kind.easy),
        long := ask(kind.hard, model=strong,
                    rules='two   spaces stay'),
        paste(first(quick, long)),
    )[-1]


def after(): return 'stays too'
'''


def find_face(name, source=SOURCE):
    functions = find_functions(ast.parse(LIBRARY)) | find_functions(ast.parse(source))
    return read_face(functions[name]) if name in functions else None


def read(source=SOURCE, name='tidy'):
    return read_drawing(source, name, lambda wanted: find_face(wanted, source))


def write(drawing, source=SOURCE):
    return write_drawing(source, drawing, lambda wanted: find_face(wanted, source))


class Reading(unittest.TestCase):
    def test_every_element_is_a_part_and_every_name_a_wire(self):
        drawing = read()
        self.assertEqual([part.id for part in drawing.parts], ['kind', 'quick', 'long', 'paste'])
        self.assertEqual([(str(end), to, name) for end, to, name in drawing.wires()], [
            ('said', 'kind', 'said'), ('kind.easy', 'quick', 'said'), ('kind.hard', 'long', 'said'),
            ('quick', 'paste', 'said'), ('long', 'paste', 'said')])
        self.assertEqual(drawing.part('paste').socket('said').rule, 'first')
        self.assertEqual(drawing.part('kind').note, 'which way')
        self.assertEqual(drawing.part('long').socket('model').value, 'strong')
        self.assertEqual((drawing.results, drawing.problems), ((), ()))

    def test_the_face_is_in_the_def_line_and_never_in_the_body(self):
        body = "@node\ndef plain(said, size=3) -> None:\n    from gruve import Model\n    return Model('x')\n"
        face = read_face(find_functions(ast.parse(body))['plain'])
        self.assertEqual((face.inputs, face.outputs, face.is_drawn), (('said',), (), False))
        self.assertEqual([(item.name, item.value) for item in face.settings], [('size', '3')])
        self.assertIsNone(read_face(find_functions(ast.parse('def helper(x): return x'))['helper']))

    def test_calls_in_calls_and_pipes_are_the_same_drawing(self):
        def shape(body):
            source = f'@node\ndef tidy(said):\n    return ({body},)[-1]\n'
            drawing = read(source)
            self.assertEqual(drawing.problems, ())
            return [(str(end), to) for end, to, _ in drawing.wires()]

        nested = shape('paste(trim(ask(said)))')
        self.assertEqual(nested, [('said', 'ask'), ('ask', 'trim'), ('trim', 'paste')])
        self.assertEqual(shape('said | ask | trim | paste'), nested)
        self.assertEqual(shape("said | ask(rules='x') | trim | paste"), nested)

    def test_what_is_more_than_a_wire_is_named_and_the_rest_still_shows(self):
        drawing = read(
            '@node\ndef tidy(said):\n    return (\n        a := trim(said + "!"),\n'
            '        paste(said),\n        nobody(said),\n    )[-1]\n'
        )
        self.assertEqual([part.id for part in drawing.parts], ['paste', 'nobody'])
        self.assertEqual([row for row, _ in drawing.problems], [4, 6])
        self.assertIn('said + "!"', drawing.problems[0][1])

    def test_an_output_that_is_not_there(self):
        problems = read('@node\ndef tidy(said):\n    return (a := sort(said), paste(a), paste(a.soft))[-1]\n').problems
        self.assertEqual([text for _, text in problems], ['`a` has easy, hard: pick one', '`a` has no output `soft`'])


class Changing(unittest.TestCase):
    def test_writing_what_was_read_changes_nothing(self):
        self.assertEqual(write(read()), SOURCE)

    def test_one_change_leaves_every_other_line_as_it_was(self):
        made = write(connect(read(), End('said'), 'paste', 'said'))
        self.assertEqual(made, SOURCE.replace('first(quick, long)', 'first(quick, long, said)'))

    def test_a_second_wire_gets_a_rule_and_the_last_one_loses_it(self):
        drawing = connect(read(), End('said'), 'quick', 'said')
        self.assertIn('quick := trim(first(kind.easy, said)),', write(drawing))
        drawing = set_rule(drawing, 'quick', 'said', 'each')
        self.assertIn('trim(each(kind.easy, said))', write(drawing))
        drawing = reorder_ends(drawing, 'quick', 'said', (End('said'), End('kind', 'easy')))
        self.assertIn('trim(each(said, kind.easy))', write(drawing))
        self.assertIn('quick := trim(said),', write(disconnect(drawing, End('kind', 'easy'), 'quick', 'said')))

    def test_order_follows_the_wires_and_a_loop_is_refused(self):
        drawing, name = add_part(read(), find_face('trim'), End('long'))
        self.assertEqual(name, 'trimmed')
        drawing = connect(drawing, End('trimmed'), 'quick', 'said')
        rows = [line.split(':=')[0].strip() for line in write(drawing).split('\n') if ':=' in line]
        self.assertEqual(rows, ['kind', 'long', 'trimmed', 'quick'])
        with self.assertRaisesRegex(CannotDraw, 'back into itself'):
            connect(drawing, End('quick'), 'long', 'said')

    def test_a_wire_is_never_named_like_a_node(self):
        source = '@node\ndef tidy(said):\n    return (paste(trim(said)),)[-1]\n'
        made = write(connect(read(source), End('trim'), '', ''), source)
        self.assertIn('trimmed := trim(said),\n        paste(trimmed),\n        trimmed,\n', made)
        with self.assertRaisesRegex(CannotDraw, 'taken'):
            rename_part(read(), 'quick', 'trim')

    def test_renaming_follows_every_use(self):
        made = write(rename_part(read(), 'kind', 'way'))
        self.assertIn('way := sort(said)', made)
        self.assertIn('trim(way.easy)', made)
        self.assertIn('ask(way.hard, model=strong', made)
        self.assertNotIn('kind', made)

    def test_removing_joins_up_the_wire_that_it_passed_on(self):
        self.assertIn('paste(first(long, kind.easy))', write(remove_parts(read(), ['quick'])))
        made = write(remove_parts(read(), ['kind']))
        self.assertIn('quick := trim(),', made)
        ast.parse(made)

    def test_settings(self):
        made = write(set_value(read(), 'paste', 'keys', "'ctrl+v'"))
        self.assertIn("paste(first(quick, long), keys='ctrl+v')", made)
        self.assertIn("paste(first(quick, long)),", write(set_value(read(made), 'paste', 'keys', ''), made))
        with self.assertRaisesRegex(CannotDraw, 'not a Python value'):
            set_value(read(), 'paste', 'keys', 'a b')

    def test_what_comes_out(self):
        drawing = connect(read(), End('long'), '', '')
        made = write(drawing)
        self.assertTrue(made.partition(')[-1]')[0].rstrip().endswith('long,'))
        self.assertEqual(read(made).results, (Socket('', (End('long'),)),))
        # A node with an output that ends the tuple would come out, so nothing has to be said instead.
        source = '@node\ndef tidy(said):\n    return (a := trim(said),)[-1]\n'
        self.assertEqual(read(source).results, (Socket('', (End('a'),)),))
        made = write(disconnect(read(source), End('a'), '', ''), source)
        self.assertIn('None,', made)
        self.assertEqual(read(made).results, ())

    def test_everything_can_be_taken_out(self):
        made = write(remove_parts(read(), ['kind', 'quick', 'long', 'paste']))
        self.assertEqual(read(made).parts, ())


class Names(unittest.TestCase):
    def test_a_number_goes_on_counting(self):
        self.assertEqual(find_free_name('draft', {'draft'}), 'draft_2')
        self.assertEqual(find_free_name('draft_1', {'draft_1', 'draft_2'}), 'draft_3')
        self.assertEqual(find_free_name('draft_1', set()), 'draft_1')

    def test_a_wire_is_named_after_what_was_asked_for(self):
        drawing = read('@node\ndef tidy(said):\n    return (notes := trim(said), notes)[-1]\n')
        for calls, name in ('tidy_tasks', 'tasks'), ('shout', 'after_shout'), ('tidy_notes', 'notes_2'), (
                'send_if', 'if_'):
            self.assertEqual(name_wire(drawing, calls, None), name)

    def test_a_wire_makes_way_for_a_node_of_its_name(self):
        drawing = read('@node\ndef tidy(said):\n    return (notes := trim(said), notes)[-1]\n')
        changed, end, other = free_name(drawing, 'notes', End('notes'), None)
        self.assertEqual((end, other, changed.results), (End('notes_1'), None, (Socket('', (End('notes_1'),)),)))
        self.assertEqual(free_name(drawing, 'shout', None), (drawing, None))


class Grouping(unittest.TestCase):
    def test_several_nodes_become_one_that_does_the_same(self):
        made = group_parts(SOURCE, read(), ['quick', 'long'], 'edit', lambda name: find_face(name))
        inner, outer = read(made, 'edit'), read(made)
        self.assertEqual((inner.problems, outer.problems), ((), ()))
        self.assertEqual(inner.inputs, ('easy', 'hard'))
        self.assertEqual([setting.name for setting in inner.settings], ['strong'])
        # They only meet each other, so what happens there goes inside with them.
        self.assertEqual(inner.results, (Socket('', (End('quick'), End('long')), 'first'),))
        self.assertIn('paste(edit_1)', made)
        self.assertIn('edit(kind.easy, kind.hard, strong=strong)', made)
        self.assertLess(made.index('def edit'), made.index('def tidy'))
        self.assertIn("BEFORE = 1  # stays", made)

    def test_what_goes_to_different_places_keeps_a_way_out_for_each(self):
        source = SOURCE.replace('    )[-1]', '        paste(quick),\n    )[-1]')
        made = group_parts(source, read(source), ['quick', 'long'], 'edit', lambda name: find_face(name))
        self.assertEqual([socket.name for socket in read(made, 'edit').results], ['quick', 'long'])
        self.assertIn('paste(first(edit_1.quick, edit_1.long))', made)
        self.assertIn('paste(edit_1.quick)', made)

    def test_with_one_way_out_the_wire_keeps_its_name(self):
        made = group_parts(SOURCE, read(), ['kind', 'quick'], 'edit', lambda name: find_face(name))
        self.assertIn(
            'quick', [part.id for part in read(made).parts] + [socket.name for socket in read(made, 'edit').results]
        )
        self.assertEqual(read(made).problems, ())

    def test_nothing_comes_out_of_acts(self):
        made = group_parts(SOURCE, read(), ['paste'], 'finish', lambda name: find_face(name))
        self.assertIn('def finish(quick, long) -> None:', made)
        self.assertIn('        finish(quick, long),\n    )[-1]', made)


if __name__ == '__main__':
    unittest.main()
