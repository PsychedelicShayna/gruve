import copy
import unittest
from model import fresh, operation, select, patch, evaluate, upgrade, BUILTIN_PRESETS, validate_preset


class ModelTests(unittest.TestCase):
    def setUp(self): self.s = fresh()
    def runop(self, **c):
        candidate = copy.deepcopy(self.s); selected = operation(candidate, c); self.s = candidate; return selected
    def dots(self): self.runop(op='create', object={'id': 'd', 'type': 'dot', 'color': '#0088ff'}, count=10)
    def card(self, i='c', **params): self.runop(op='create', object={'id': i, 'type': 'card', 'title': 'T', 'text': 'body', **params})

    # ---- presets
    def test_card_expands_into_primitives_with_stable_child_ids(self):
        self.card()
        self.assertEqual(self.s['objects']['c']['type'], 'group')
        self.assertEqual(self.s['objects']['c']['children'], ['c/bg', 'c/title', 'c/body'])
        self.assertEqual(self.s['objects']['c/body']['text'], 'body')
        self.assertEqual(self.s['objects']['c/bg']['w'], 'fill')

    def test_single_item_preset_is_an_alias_not_a_group(self):
        self.dots()
        self.assertEqual(self.s['objects']['d-0']['type'], 'ellipse')
        self.assertEqual(self.s['objects']['d-0']['preset'], 'dot')

    def test_parameter_change_reexpands_and_keeps_edges(self):
        self.card(); self.dots()
        self.runop(op='link', id='e', **{'from': 'c/body', 'to': 'd-0'})
        self.runop(op='set', select='c', props={'text': 'new'})
        self.assertEqual(self.s['objects']['c/body']['text'], 'new')
        self.assertIn('e', self.s['objects'])

    def test_parameter_change_keeps_instance_group_edits(self):
        self.card()
        self.runop(op='set', select='c', props={'outline': True, 'padding': 30})
        self.runop(op='set', select='c', props={'text': 'x'})
        self.assertTrue(self.s['objects']['c']['outline'])
        self.assertEqual(self.s['objects']['c']['padding'], 30)
        self.assertEqual(self.s['objects']['c/body']['text'], 'x')

    def test_parameter_change_keeps_removed_instance_group_field(self):
        self.card()
        self.runop(op='set', select='c', props={'layout': None})
        self.runop(op='set', select='c', props={'text': 'x'})
        self.assertNotIn('layout', self.s['objects']['c'])

    def test_redefined_preset_drops_obsolete_parameters_on_reexpand(self):
        def definition(params, parameter):
            return {'name': 'badge', 'params': params, 'items': [
                {'id': 'label', 'type': 'text', 'text': '${' + parameter + '}'}, {'id': 'back', 'type': 'rect', 'w': 20, 'h': 20}]}
        self.runop(op='define', preset=definition({'old': 'first'}, 'old'))
        self.runop(op='create', object={'id': 'badge-1', 'type': 'badge', 'old': 'custom'})
        self.runop(op='define', preset=definition({'new': 'second'}, 'new'))
        self.runop(op='set', select='badge-1', props={'new': 'updated'})
        self.assertEqual(self.s['objects']['badge-1']['params'], {'new': 'updated'})
        self.assertEqual(self.s['objects']['badge-1/label']['text'], 'updated')

    def test_redefined_alias_updates_its_primitive_fields(self):
        self.runop(op='define', preset={'name': 'tag', 'params': {'old': 'before'},
                                        'items': [{'id': 'text', 'type': 'text', 'text': '${old}'}]})
        self.runop(op='create', object={'id': 'tag-1', 'type': 'tag', 'old': 'mine'})
        self.runop(op='define', preset={'name': 'tag', 'params': {'new': 'after'},
                                        'items': [{'id': 'text', 'type': 'text', 'text': '${new}'}]})
        self.runop(op='set', select='tag-1', props={'new': 'changed'})
        self.assertEqual(self.s['objects']['tag-1']['params'], {'new': 'changed'})
        self.assertEqual(self.s['objects']['tag-1']['text'], 'changed')

    def test_redefined_alias_with_default_parameters_preserves_explicit_edits(self):
        self.runop(op='define', preset={'name': 'tag', 'params': {'old': 'before'},
                                        'items': [{'id': 'text', 'type': 'text', 'text': '${old}', 'size': 12, 'color': 'blue'}]})
        self.runop(op='create', object={'id': 'tag-1', 'type': 'tag'})
        self.runop(op='set', select='tag-1', props={'size': 30, 'color': 'red'})
        self.runop(op='define', preset={'name': 'tag', 'params': {'new': 'after'},
                                        'items': [{'id': 'text', 'type': 'text', 'text': '${new}', 'size': 12, 'color': 'blue'}]})
        self.runop(op='set', select='tag-1', props={'new': 'updated'})
        obj = self.s['objects']['tag-1']
        self.assertEqual((obj['text'], obj['size'], obj['color']), ('updated', 30, 'red'))
        self.assertNotIn('old', obj['params'])

    def test_reordered_preset_children_require_explicit_reset_before_reexpansion(self):
        self.card()
        reordered = list(reversed(self.s['objects']['c']['children']))
        self.runop(op='set', select='c', props={'children': reordered})
        with self.assertRaisesRegex(ValueError, 'resetOverrides'):
            self.runop(op='set', select='c', props={'text': 'updated'})
        self.runop(op='set', select='c', props={'text': 'updated'}, resetOverrides=True)
        self.assertEqual(self.s['objects']['c/body']['text'], 'updated')

    def test_preset_parameters_reject_board_managed_names(self):
        for name in ('type', 'parent', 'preset', 'params', 'measured', 'box', 'overridden', 'x'):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'collides'):
                self.runop(op='define', preset={
                    'name': 'bad', 'params': {name: 'value'},
                    'items': [{'id': 'shape', 'type': 'rect', 'w': 10, 'h': 10}]})

    def test_ungroup_clears_redefinition_baseline_before_reusing_id(self):
        def definition(width):
            return {'name': 'tag', 'params': {'width': width}, 'group': {'w': {'$': 'width'}},
                    'items': [{'id': 'body', 'type': 'rect', 'w': 5, 'h': 5}]}
        self.runop(op='define', preset=definition(10))
        self.runop(op='create', object={'id': 'g', 'type': 'tag'})
        self.runop(op='define', preset=definition(20))
        self.runop(op='ungroup', select='g')
        self.runop(op='remove', select='g/body')
        self.runop(op='create', object={'id': 'g', 'type': 'tag'})
        self.runop(op='set', select='g', props={'width': 30})
        self.assertEqual(self.s['objects']['g']['w'], 30)
        self.assertNotIn('g', self.s.get('preset_baselines', {}))

    def test_direct_child_edit_protects_against_silent_loss(self):
        self.card()
        self.runop(op='set', select='c/body', props={'color': '#ff0000'})
        self.assertTrue(self.s['objects']['c']['overridden'])
        with self.assertRaises(ValueError): self.runop(op='set', select='c', props={'text': 'x'})
        self.runop(op='set', select='c', props={'text': 'x'}, resetOverrides=True)
        self.assertNotIn('overridden', self.s['objects']['c'])
        self.assertEqual(self.s['objects']['c/body']['color'], '#dde5f1')

    def test_unknown_parameter_names_the_accepted_ones(self):
        with self.assertRaisesRegex(ValueError, 'accepts .*title'): self.card(bogus=1)

    def test_optional_title_omitted_via_when(self):
        self.runop(op='create', object={'id': 'c', 'type': 'card', 'text': 'only body'})
        self.assertEqual(self.s['objects']['c']['children'], ['c/bg', 'c/body'])

    def test_user_preset_with_expressions_and_repeat(self):
        with self.assertRaises(ValueError):  # repeat over something that is not an array parameter fails at define time
            self.runop(op='define', preset={'name': 'stairs', 'params': {'n': 3, 'step': 20}, 'items': [
                {'repeat': 'steps', 'as': 's', 'index': 'i', 'items': [{'id': 'r${i}', 'type': 'rect', 'w': {'$': 'step*(i+1)'}, 'h': {'$': 'step'}, 'y': {'$': 'i*step'}}]}]})
        self.runop(op='define', preset={'name': 'stairs', 'params': {'steps': [1, 2, 3], 'step': 20}, 'items': [
            {'repeat': 'steps', 'as': 's', 'index': 'i', 'items': [{'id': 'r${i}', 'type': 'rect', 'w': {'$': 'step*s'}, 'h': {'$': 'step'}, 'y': {'$': 'i*step'}}]}]})
        self.runop(op='create', object={'id': 'x', 'type': 'stairs', 'steps': [1, 2]})
        self.assertEqual(self.s['objects']['x']['children'], ['x/r0', 'x/r1'])
        self.assertEqual(self.s['objects']['x/r1']['w'], 40)
        self.assertEqual(self.s['objects']['x/r1']['y'], 20)

    def test_literal_text_is_not_reinterpreted(self):
        self.card(text='costs ${price}')
        self.assertEqual(self.s['objects']['c/body']['text'], 'costs ${price}')

    def test_expression_language_is_tiny(self):
        self.assertEqual(evaluate('(w - 30) / 2', {'w': 100}), 35)
        self.assertEqual(evaluate('-size', {'size': 5}), -5)
        for bad in ('w ** 2', 'import os', '1/0', 'w +', '__x__'):
            with self.assertRaises(ValueError): evaluate(bad, {'w': 1})

    def test_builtin_presets_are_valid(self):
        for d in BUILTIN_PRESETS.values(): validate_preset(d)

    def test_table_nests_cells_under_the_instance(self):
        self.runop(op='create', object={'id': 't', 'type': 'table', 'rows': [['a', 'b'], ['c', 'd']], 'cols': 2})
        self.assertEqual(self.s['objects']['t/cell-1-0']['parent'], 't')
        self.assertEqual(self.s['objects']['t/cell-1-0/text']['parent'], 't/cell-1-0')
        self.assertEqual(self.s['objects']['t/cell-1-0/text']['text'], 'c')

    # ---- tree
    def test_group_converts_children_to_local_coordinates(self):
        self.dots(); self.runop(op='move', select='d-1', to=[100, 50]); self.runop(op='move', select='d-0', to=[20, 10])
        self.runop(op='group', id='g', select=['d-0', 'd-1'])
        g = self.s['objects']['g']
        self.assertEqual((g['x'], g['y']), (20, 10))
        self.assertEqual((self.s['objects']['d-1']['x'], self.s['objects']['d-1']['y']), (80, 40))
        self.runop(op='move', select='g', by=[5, 5])
        self.assertEqual(self.s['objects']['d-1']['x'], 80)  # children do not move in their own frame
        self.runop(op='ungroup', select='g')
        self.assertEqual((self.s['objects']['d-1']['x'], self.s['objects']['d-1']['y']), (105, 55))

    def test_ownership_changes_wait_for_paused_physics_report(self):
        self.runop(op='create', items=[
            {'id': 'g', 'type': 'group', 'body': True},
            {'id': 'r', 'type': 'rect', 'x': 30, 'w': 10, 'h': 10}])
        self.runop(op='reparent', select='r', into='g')
        self.runop(op='impulse', select='g', velocity=[240, 0])
        with self.assertRaisesRegex(ValueError, 'pause'):
            self.runop(op='reparent', select='r', into=None)
        with self.assertRaisesRegex(ValueError, 'pause'):
            self.runop(op='ungroup', select='g')
        self.runop(op='physics', props={'enabled': False})
        with self.assertRaisesRegex(ValueError, 'report'):
            self.runop(op='reparent', select='r', into=None)
        self.s['world_positions_stale'] = False  # a full paused browser acknowledgment
        self.runop(op='reparent', select='r', into=None)
        self.assertEqual(self.s['objects']['r']['x'], 30)

    def test_move_group_and_descendant_translates_once(self):
        self.runop(op='create', items=[
            {'id': 'g', 'type': 'group', 'x': 100, 'y': 20, 'z': 10},
            {'id': 'child', 'type': 'rect', 'x': 125, 'y': 25, 'z': 13, 'w': 20, 'h': 20}])
        self.runop(op='reparent', select='child', into='g')
        self.runop(op='move', select={}, by=[7, 9, 4])
        objects = self.s['objects']
        self.assertEqual((objects['g']['x'], objects['g']['y'], objects['g']['z']), (107, 29, 14))
        self.assertEqual((objects['child']['x'], objects['child']['y'], objects['child']['z']), (25, 5, 3))


    def test_reparent_keeps_world_position(self):
        self.dots(); self.runop(op='create', object={'id': 'g', 'type': 'group', 'x': 100, 'y': 100})
        self.runop(op='move', select='d-0', to=[130, 140])
        self.runop(op='reparent', select='d-0', into='g')
        self.assertEqual((self.s['objects']['d-0']['x'], self.s['objects']['d-0']['y']), (30, 40))
        self.assertEqual(self.s['objects']['g']['children'], ['d-0'])
        self.runop(op='reparent', select='d-0', into=None)
        self.assertEqual((self.s['objects']['d-0']['x'], self.s['objects']['d-0']['y']), (130, 140))

    def test_moving_a_laid_out_child_is_rejected_with_guidance(self):
        self.card()
        with self.assertRaisesRegex(ValueError, 'positioned by the layout'): self.runop(op='move', select='c/body', by=[1, 1])

    def test_removing_a_group_removes_children_and_edges(self):
        self.card(); self.dots(); self.runop(op='link', id='e', **{'from': 'd-0', 'to': 'c/title'})
        self.runop(op='remove', select='c')
        self.assertFalse({'c', 'c/bg', 'c/title', 'e'} & set(self.s['objects']))

    # ---- edges
    def test_edge_anchors_validated(self):
        self.runop(op='create', object={'id': 'p', 'type': 'polygon', 'points': [[0, 0], [10, 0], [10, 10], [0, 10]]}); self.dots()
        self.runop(op='link', id='ok', **{'from': {'id': 'p', 'vertex': 3}, 'to': {'id': 'd-0', 'side': 'left', 'offset': 0.3}})
        self.runop(op='link', id='pt', **{'from': [0, 0], 'to': 'd-1'})
        with self.assertRaises(ValueError): self.runop(op='link', id='v', **{'from': {'id': 'p', 'vertex': 4}, 'to': 'd-0'})
        with self.assertRaises(ValueError): self.runop(op='link', id='s', **{'from': {'id': 'd-0', 'side': 'diagonal'}, 'to': 'd-1'})
        with self.assertRaises(ValueError): self.runop(op='link', id='ee', **{'from': 'ok', 'to': 'd-1'})
        self.runop(op='set', select='p', props={'points': [[0, 0], [1, 0], [0, 1], [1, 1], [2, 2]]})  # growing is fine
        with self.assertRaisesRegex(ValueError, 'no vertex 3'):  # shrinking below a referenced vertex is not
            self.runop(op='set', select='p', props={'points': [[0, 0], [1, 0], [1, 1]]})

    def test_fixed_3d_anchor_validates_each_coordinate(self):
        self.runop(op='link', id='point', **{'from': [0, 0], 'to': [10, 20, 30]})
        self.assertEqual(self.s['objects']['point']['to'], [10, 20, 30])
        for bad in ([1], [1, 2, 3, 4], [1, 2, '3'], [1, 2, float('nan')]):
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    self.runop(op='link', id='bad', **{'from': [0, 0], 'to': bad})

    def test_layout_grid_skips_interleaved_root_edge_without_consuming_a_cell(self):
        self.runop(op='create', items=[
            {'id': 'a', 'type': 'rect', 'w': 10, 'h': 10},
            {'id': 'b', 'type': 'rect', 'w': 10, 'h': 10}])
        self.runop(op='link', id='edge', props={'x': 37, 'y': 49}, **{'from': 'a', 'to': 'b'})
        self.runop(op='create', items=[
            {'id': 'c', 'type': 'rect', 'w': 10, 'h': 10},
            {'id': 'd', 'type': 'rect', 'w': 10, 'h': 10}])
        selected = self.runop(op='layout', select={'roots': True}, mode='grid', spacing=25)
        self.assertEqual(selected, ['a', 'b', 'edge', 'c', 'd'])
        self.assertEqual([(self.s['objects'][i]['x'], self.s['objects'][i]['y'])
                          for i in ('a', 'b', 'c', 'd')],
                         [(0, 0), (25, 0), (0, 25), (25, 25)])
        self.assertEqual((self.s['objects']['edge']['x'], self.s['objects']['edge']['y']), (37, 49))

    def test_layout_scatter_ignores_explicitly_selected_edge_for_random_slots(self):
        self.runop(op='create', items=[
            {'id': 'a', 'type': 'rect', 'w': 10, 'h': 10},
            {'id': 'b', 'type': 'rect', 'w': 10, 'h': 10}])
        self.runop(op='link', id='edge', props={'x': 37, 'y': 49}, **{'from': 'a', 'to': 'b'})
        self.runop(op='create', object={'id': 'c', 'type': 'rect', 'w': 10, 'h': 10})
        without_edge = copy.deepcopy(self.s)
        operation(without_edge, {'op': 'layout', 'select': ['a', 'b', 'c'],
                                 'mode': 'scatter', 'seed': 42, 'spread': 100})
        selected = self.runop(op='layout', select=['a', 'edge', 'b', 'c'],
                              mode='scatter', seed=42, spread=100)
        self.assertEqual(selected, ['a', 'edge', 'b', 'c'])
        self.assertEqual([(self.s['objects'][i]['x'], self.s['objects'][i]['y'])
                          for i in ('a', 'b', 'c')],
                         [(without_edge['objects'][i]['x'], without_edge['objects'][i]['y'])
                          for i in ('a', 'b', 'c')])
        self.assertEqual((self.s['objects']['edge']['x'], self.s['objects']['edge']['y']), (37, 49))
        self.assertEqual(self.runop(op='layout', select='edge', mode='grid'), ['edge'])
        self.assertEqual((self.s['objects']['edge']['x'], self.s['objects']['edge']['y']), (37, 49))

    # ---- selection and misc
    def test_type_filter_matches_preset_name(self):
        self.card(); self.dots()
        self.assertEqual(select(self.s, {'type': 'card'}), ['c'])
        self.assertEqual(select(self.s, {'preset': 'dot', 'limit': 2}), ['d-0', 'd-1'])
        self.assertEqual(select(self.s, {'parent': 'c'}), ['c/bg', 'c/title', 'c/body'])
        self.assertEqual(len(select(self.s, {'roots': True})), 11)

    def test_set_null_deletes_and_read_only_fields_rejected(self):
        self.runop(op='create', object={'id': 'r', 'type': 'rect', 'w': 10, 'h': 10, 'rx': 3})
        self.runop(op='set', select='r', props={'rx': None}); self.assertNotIn('rx', self.s['objects']['r'])
        for props in ({'box': {}}, {'parent': 'x'}, {'type': 'ellipse'}):
            with self.assertRaises(ValueError): self.runop(op='set', select='r', props=props)

    def test_sizing_keywords_validated(self):
        self.runop(op='create', object={'id': 'r', 'type': 'rect', 'w': 'fill', 'h': 10})
        with self.assertRaises(ValueError): self.runop(op='create', object={'id': 'r2', 'type': 'rect', 'w': 'hug', 'h': 10})
        with self.assertRaises(ValueError): self.runop(op='create', object={'id': 'r3', 'type': 'rect', 'w': -1, 'h': 10})
        self.runop(op='create', object={'id': 'g', 'type': 'group', 'w': 'hug', 'h': 'fill'})

    def test_view_requires_a_target(self):
        self.dots()
        with self.assertRaises(ValueError): self.runop(op='view')
        self.assertEqual(self.runop(op='view', fit={'type': 'dot', 'limit': 2}), ['d-0', 'd-1'])

    def test_patch_marks_only_changed_fields(self):
        self.dots(); old = copy.deepcopy(self.s); self.runop(op='set', select='d-0', props={'tags': ['x']})
        self.assertEqual(patch(old, self.s)['fields']['d-0'], ['tags'])

    def test_upgrade_from_v2_preserves_ids_and_relinks(self):
        old = {'objects': {
            'a': {'id': 'a', 'type': 'card', 'x': 0, 'y': 0, 'title': 'A', 'text': 'x', 'width': 300},
            'b': {'id': 'b', 'type': 'dot', 'x': 500, 'y': 0, 'radius': 6, 'color': '#ff0000'},
            'ab': {'id': 'ab', 'type': 'arrow', 'from': 'a', 'to': 'b', 'text': 'then'},
            'g': {'id': 'g', 'type': 'group', 'x': 100, 'y': 100, 'members': ['b'], 'title': 'box'},
        }, 'physics': {'enabled': True}}
        new = upgrade(old)
        self.assertEqual(new['objects']['a']['preset'], 'card'); self.assertEqual(new['objects']['a']['w'], 300)
        self.assertEqual(new['objects']['ab']['type'], 'edge'); self.assertEqual(new['objects']['ab']['label'], 'then'); self.assertEqual(new['objects']['ab']['head'], 'arrow')
        self.assertEqual(new['objects']['b']['parent'], 'g'); self.assertEqual(new['objects']['b']['x'], 400)
        self.assertTrue(new['physics']['enabled'])

    def test_upgrade_nested_groups_ignore_key_order_and_keep_edges_as_roots(self):
        old = {'objects': {
            'A': {'id': 'A', 'type': 'group', 'x': 10, 'y': 20, 'members': ['B', 'L']},
            'B': {'id': 'B', 'type': 'group', 'x': 110, 'y': 20, 'members': ['C']},
            'C': {'id': 'C', 'type': 'rectangle', 'x': 110, 'y': 70},
            'L': {'id': 'L', 'type': 'line', 'from': 'B', 'to': 'C'},
        }}
        new = upgrade(old)['objects']
        self.assertEqual((new['C']['x'] + new['B']['x'] + new['A']['x'], new['C']['y'] + new['B']['y'] + new['A']['y']), (110, 70))
        self.assertNotIn('parent', new['L']); self.assertEqual(new['A']['children'], ['B'])

    # ---- adversarial review regressions
    def test_nested_preset_child_edit_is_protected(self):
        self.runop(op='create', object={'id': 't', 'type': 'table', 'rows': [['a', 'b'], ['c', 'd']], 'cols': 2})
        cell = next(i for i, o in self.s['objects'].items() if o['type'] == 'text' and o['parent'] != 't' and o.get('text') == 'a')
        self.runop(op='set', select=cell, props={'text': 'FIXED'})
        with self.assertRaisesRegex(ValueError, 'resetOverrides'): self.runop(op='set', select='t', props={'cols': 1})

    def test_moving_a_preset_child_is_protected(self):
        self.runop(op='create', object={'id': 'k', 'type': 'cube', 'size': 50}); self.runop(op='move', select='k/back', by=[5, 0])
        with self.assertRaisesRegex(ValueError, 'resetOverrides'): self.runop(op='set', select='k', props={'size': 60})

    def test_impulse_applies_once_to_selected_descendants_of_one_root(self):
        self.runop(op='create', object={'id': 'k', 'type': 'cube', 'size': 50})
        self.runop(op='impulse', select={'parent': 'k'}, velocity=[10, 0])
        self.assertEqual(self.s['objects']['k']['vx'], 10)

    def test_group_props_cannot_impersonate_a_preset(self):
        self.runop(op='create', items=[{'id': 'p', 'type': 'rect', 'w': 5, 'h': 5}, {'id': 'q', 'type': 'rect', 'w': 5, 'h': 5}])
        with self.assertRaisesRegex(ValueError, 'preset'): self.runop(op='group', id='g', select=['p', 'q'], props={'preset': 'card'})

    def test_group_origin_from_props_keeps_member_world_positions(self):
        self.runop(op='create', items=[{'id': 'p', 'type': 'rect', 'x': 100, 'y': 0, 'z': 15, 'w': 5, 'h': 5}, {'id': 'q', 'type': 'rect', 'x': 200, 'y': 0, 'w': 5, 'h': 5}])
        self.runop(op='group', id='g', select=['p', 'q'], props={'x': 0, 'z': 100})
        o = self.s['objects']
        self.assertEqual((o['g']['x'] + o['p']['x'], o['g']['z'] + o['p']['z']), (100, 15))
        self.runop(op='ungroup', select='g')
        p = self.s['objects']['p']
        self.assertEqual((p['x'], p.get('z', 0)), (100, 15))

    def test_reparent_keeps_world_z(self):
        self.runop(op='create', items=[{'id': 'g', 'type': 'group', 'z': 50}, {'id': 'r', 'type': 'rect', 'z': 12, 'w': 5, 'h': 5}])
        self.runop(op='reparent', select='r', into='g')
        self.assertEqual(self.s['objects']['r']['z'], -38)
        self.runop(op='reparent', select='r', into=None)
        self.assertEqual(self.s['objects']['r']['z'], 12)

    def test_reparent_out_of_layout_uses_reported_origin(self):
        self.runop(op='create', items=[{'id': 'g', 'type': 'group', 'x': 100, 'y': 200, 'layout': {'type': 'stack'}}, {'id': 'r', 'type': 'rect', 'x': 999, 'y': 999, 'w': 5, 'h': 5}])
        self.runop(op='reparent', select='r', into='g')
        self.s['objects']['g']['box'] = {'x': 100, 'y': 200, 'w': 5, 'h': 5, 'ox': 100, 'oy': 200}
        self.s['objects']['r']['box'] = {'x': 100, 'y': 200, 'w': 5, 'h': 5, 'ox': 100, 'oy': 200}
        self.s['layout_origins_stale'] = False
        self.runop(op='reparent', select='r', into=None)
        self.assertEqual((self.s['objects']['r']['x'], self.s['objects']['r']['y']), (100, 200))

    def test_reparent_from_unreported_layout_is_rejected(self):
        self.runop(op='create', items=[
            {'id': 'a', 'type': 'rect', 'x': 100, 'w': 20, 'h': 20},
            {'id': 'b', 'type': 'rect', 'x': 200, 'w': 20, 'h': 20}])
        self.runop(op='group', id='row', select=['a', 'b'], props={'layout': {'type': 'row'}, 'padding': 10})
        with self.assertRaisesRegex(ValueError, 'layout origins'):
            self.runop(op='reparent', select='b', into=None)

    def test_layout_edit_invalidates_prior_origin_report(self):
        self.runop(op='create', items=[
            {'id': 'L', 'type': 'group', 'layout': {'type': 'row'}, 'children': []},
            {'id': 'r', 'type': 'rect', 'w': 5, 'h': 5}])
        self.runop(op='reparent', select='r', into='L')
        self.s['objects']['L']['box'] = {'x': 0, 'y': 0, 'w': 5, 'h': 5, 'ox': 0, 'oy': 0}
        self.s['objects']['r']['box'] = {'x': 10, 'y': 0, 'w': 5, 'h': 5, 'ox': 10, 'oy': 0}
        self.s['layout_origins_stale'] = False
        self.runop(op='set', select='L', props={'padding': 30})
        with self.assertRaisesRegex(ValueError, 'layout origins'):
            self.runop(op='reparent', select='r', into=None)

    def test_free_child_move_invalidates_ancestor_layout_origin(self):
        self.runop(op='create', items=[
            {'id': 'L', 'type': 'group', 'w': 100, 'layout': {'type': 'stack', 'align': 'center'}},
            {'id': 'F', 'type': 'group'},
            {'id': 'a', 'type': 'rect', 'w': 10, 'h': 10},
            {'id': 'b', 'type': 'rect', 'x': 10, 'w': 10, 'h': 10}])
        self.runop(op='reparent', select=['a', 'b'], into='F')
        self.runop(op='reparent', select='F', into='L')
        self.s['objects']['L']['box'] = {'ox': 0, 'oy': 0}
        self.s['objects']['F']['box'] = {'ox': 40, 'oy': 0}
        self.s['layout_origins_stale'] = False
        self.runop(op='move', select='b', by=[20, 0])
        with self.assertRaisesRegex(ValueError, 'layout origins'):
            self.runop(op='reparent', select='F', into=None)

    def test_builtin_presets_cannot_be_redefined(self):
        with self.assertRaisesRegex(ValueError, 'built-in'):
            self.runop(op='define', preset={'name': 'card', 'params': {}, 'items': [{'id': 'a', 'type': 'rect', 'w': 1, 'h': 1}]})

    def test_reexpand_refuses_to_overwrite_unrelated_object(self):
        self.runop(op='define', preset={'name': 'clash', 'params': {'items': ['a']}, 'items': [{'repeat': 'items', 'items': [{'id': '${item}', 'type': 'rect', 'w': 1, 'h': 1}]}]})
        self.runop(op='create', items=[{'id': 'inst/x', 'type': 'ellipse', 'r': 9}, {'id': 'inst', 'type': 'clash'}])
        with self.assertRaisesRegex(ValueError, 'unrelated'): self.runop(op='set', select='inst', props={'items': ['a', 'x']})

    def test_expansion_size_is_capped_before_materializing(self):
        big = list(range(500))
        d = {'name': 'cube3', 'params': {'n': big}, 'items': [{'repeat': 'n', 'items': [{'repeat': 'n', 'as': 'j', 'index': 'k', 'items': [{'id': 'c${item}-${j}', 'type': 'rect', 'w': 1, 'h': 1}]}]}]}
        with self.assertRaisesRegex(ValueError, '2000'): self.runop(op='define', preset=d)

    def test_preset_group_cannot_replace_children(self):
        with self.assertRaisesRegex(ValueError, 'children'):
            self.runop(op='define', preset={'name': 'bad', 'params': {}, 'items': [{'id': 'a', 'type': 'rect', 'w': 1, 'h': 1}], 'group': {'children': 'x'}})

    def test_paint_accepts_colours_not_urls(self):
        self.runop(op='create', object={'id': 'r', 'type': 'rect', 'w': 1, 'h': 1, 'fill': 'none', 'color': 'rgba(10, 20, 30, .5)'})
        with self.assertRaisesRegex(ValueError, 'colour'): self.runop(op='set', select='r', props={'fill': 'url(https://example.invalid/x.svg)'})

    def test_hex_paints_require_css_lengths(self):
        self.runop(op='create', object={'id': 'paint', 'type': 'rect', 'w': 10, 'h': 10, 'color': '#123', 'fill': '#1234'})
        for valid in ('#112233', '#11223344'):
            self.runop(op='set', select='paint', props={'fill': valid})
            self.assertEqual(self.s['objects']['paint']['fill'], valid)
        for invalid in ('#12', '#12345', '#1234567', '#123456789'):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, 'colour'):
                self.runop(op='set', select='paint', props={'fill': invalid})
            self.assertEqual(self.s['objects']['paint']['fill'], '#11223344')

    def test_malformed_commands_raise_value_errors(self):
        for c in ({'op': 'create', 'object': 'x', 'count': 2}, {'op': 'physics', 'props': ['enabled']}, {'op': 'layout', 'select': {}, 'mode': 'spiral'},
                  {'op': 'create', 'object': {'id': 'a', 'type': 'rect', 'w': 1, 'h': 1}, 'duration': float('nan')}):
            with self.assertRaises(ValueError): self.runop(**c)

    def test_reported_layout_origin_follows_a_moved_parent(self):
        self.runop(op='create', items=[{'id': 'L', 'type': 'group', 'layout': {'type': 'stack'}}, {'id': 'r', 'type': 'rect', 'w': 5, 'h': 5}])
        self.runop(op='reparent', select='r', into='L')
        self.s['objects']['L']['box'] = {'x': 0, 'y': 0, 'w': 5, 'h': 5, 'ox': 0, 'oy': 0}
        self.s['objects']['r']['box'] = {'x': 8, 'y': 8, 'w': 5, 'h': 5, 'ox': 8, 'oy': 8}
        self.s['layout_origins_stale'] = False
        self.runop(op='move', select='L', by=[100, 0])
        self.runop(op='reparent', select='r', into=None)
        self.assertEqual((self.s['objects']['r']['x'], self.s['objects']['r']['y']), (108, 8))

    def test_ungroup_inside_a_layout_is_refused(self):
        self.runop(op='create', items=[{'id': 'L', 'type': 'group', 'layout': {'type': 'stack'}}, {'id': 'G', 'type': 'group'}])
        self.runop(op='reparent', select='G', into='L')
        with self.assertRaisesRegex(ValueError, 'laid-out'): self.runop(op='ungroup', select='G')

    def test_nested_ungroup_requires_separate_commands(self):
        self.runop(op='create', items=[
            {'id': 'G', 'type': 'group', 'x': 100},
            {'id': 'H', 'type': 'group', 'x': 110},
            {'id': 'leaf', 'type': 'rect', 'x': 115, 'w': 5, 'h': 5}])
        self.runop(op='reparent', select='H', into='G')
        self.runop(op='reparent', select='leaf', into='H')
        with self.assertRaisesRegex(ValueError, 'one level'):
            self.runop(op='ungroup', select=['G', 'H'])
        self.runop(op='ungroup', select='H')
        self.runop(op='ungroup', select='G')
        self.assertEqual(self.s['objects']['leaf']['x'], 115)

    def test_reexpansion_keeps_reported_boxes(self):
        self.card(); self.s['objects']['c/body']['box'] = {'x': 1, 'y': 2, 'w': 3, 'h': 4, 'ox': 1, 'oy': 2}
        self.runop(op='set', select='c', props={'text': 'longer'})
        self.assertEqual(self.s['objects']['c/body']['box']['ox'], 1)

    def test_structural_edits_inside_a_preset_are_protected(self):
        self.runop(op='create', object={'id': 'k', 'type': 'cube', 'size': 50})
        self.runop(op='group', id='pair', select=self.s['objects']['k']['children'][:2])
        with self.assertRaisesRegex(ValueError, 'resetOverrides'): self.runop(op='set', select='k', props={'size': 60})
        self.runop(op='create', items=[{'id': 't', 'type': 'table', 'rows': [['a', 'b']], 'cols': 2}, {'id': 'extra', 'type': 'rect', 'w': 1, 'h': 1}])
        cell = next(i for i in self.s['objects']['t']['children'] if self.s['objects'][i]['type'] == 'group')
        self.s['objects']['t']['box'] = {'ox': 0, 'oy': 0}
        self.s['objects'][cell]['box'] = {'ox': 10, 'oy': 10}
        self.s['layout_origins_stale'] = False
        self.runop(op='reparent', select='extra', into=cell)
        with self.assertRaisesRegex(ValueError, 'resetOverrides'): self.runop(op='set', select='t', props={'cols': 1})

class SetTests(unittest.TestCase):
    setUp = ModelTests.setUp
    runop = ModelTests.runop
    card = ModelTests.card
    def make_set(self, i='s', **fields):
        self.runop(op='create', object={'id':i, 'type':'set', **fields})

    def test_members_steal_normalize_and_lift(self):
        self.card('a'); self.make_set('inner', members=['a'])
        self.make_set('outer', members=['inner','a'])
        self.assertEqual(self.s['objects']['outer']['members'], ['inner'])
        self.make_set('other')
        self.runop(op='members', select='other', add=['a'])
        self.assertEqual(self.s['objects']['inner']['members'], [])
        self.runop(op='members', select='inner', add=['a'])
        self.runop(op='members', select='inner', remove=['a'])
        self.assertEqual(self.s['objects']['outer']['members'], ['inner','a'])
        self.assertNotIn('x', self.s['objects']['inner'])

    def test_invalid_members_and_create_membership(self):
        self.card('a'); self.make_set()
        self.runop(op='create', object={'id':'b','type':'dot','set':'s'})
        self.assertEqual(self.s['objects']['s']['members'], ['b'])
        self.assertNotIn('set', self.s['objects']['b'])
        self.make_set('outer', members=['s'])
        for member in ['s','outer','a/body','missing']:
            with self.subTest(member=member), self.assertRaises(ValueError):
                self.runop(op='members', select='s', add=[member])
        with self.assertRaises(ValueError): self.make_set('bad', x=0,y=0,w=10)
        with self.assertRaises(ValueError):
            self.runop(op='create', object={'id':'bad','type':'dot','set':'missing'})

    def test_nested_move_deduplicates_groups_edges_and_rects(self):
        self.card('a', x=10,y=20); self.card('b')
        self.runop(op='link', id='edge', **{'from':'a','to':'b'})
        self.make_set('inner',members=['a','edge'], x=1,y=2,w=30,h=40)
        self.make_set('outer',members=['inner'])
        child_before=copy.deepcopy(self.s['objects']['a/body'])
        self.runop(op='move', select=['outer','inner','a','a/body'],by=[5,7])
        self.assertEqual((self.s['objects']['a']['x'],self.s['objects']['a']['y']), (15,27))
        self.assertEqual((self.s['objects']['inner']['x'],self.s['objects']['inner']['y']), (6,9))
        self.assertNotIn('x',self.s['objects']['outer'])
        self.assertEqual(self.s['objects']['edge']['x'],0)
        self.assertEqual(self.s['objects']['a/body'],child_before)

    def test_remove_set_only_and_contents(self):
        self.card('a'); self.make_set('inner',members=['a'])
        self.make_set('outer',members=['inner'])
        self.runop(op='remove',select='inner')
        self.assertEqual(self.s['objects']['outer']['members'], ['a'])
        self.runop(op='remove',select='outer',contents=True)
        self.assertEqual(self.s['objects'], {})

    def test_group_ungroup_reparent_and_pruning_membership(self):
        for i in ['a','b']: self.runop(op='create',object={'id':i,'type':'dot'})
        self.make_set(members=['a','b'])
        self.runop(op='group',id='g',select=['a','b'])
        self.assertEqual(self.s['objects']['s']['members'], ['g'])
        self.runop(op='ungroup',select='g')
        self.assertEqual(self.s['objects']['s']['members'], ['a','b'])
        self.runop(op='group',id='g',select='a')
        self.runop(op='reparent',select='b',into='g')
        self.assertEqual(self.s['objects']['s']['members'], ['g'])
        self.runop(op='reparent',select='b',into=None)
        self.runop(op='remove',select='g')
        self.assertEqual(self.s['objects']['s']['members'], [])

    def test_filter_layout_set_props_and_zoom(self):
        self.card('a'); self.make_set('inner',members=['a'])
        self.make_set('outer',members=['inner'],x=10,y=20,w=100,h=100)
        self.assertEqual(set(select(self.s,{'set':'outer'})), {'a','inner'})
        self.runop(op='layout',select={'roots':True},mode='grid')
        self.assertEqual(self.s['objects']['outer']['x'],10)
        for op in ['group','ungroup','reparent','layout']:
            with self.assertRaisesRegex(ValueError,'sets are containers'):
                self.runop(op=op,select='inner',id='g')
        with self.assertRaisesRegex(ValueError,'members op'):
            self.runop(op='set',select='inner',props={'members':[]})
        self.runop(op='set',select='outer',props={'x':None,'title':'Title'})
        self.assertFalse({'x','y','w','h'} & self.s['objects']['outer'].keys())
        self.runop(op='view',zoom=.001)

    def entry(self):
        return {'format':'vwset','version':1,'title':'Test','kind':'board','root':None,
                'objects':copy.deepcopy(self.s['objects']), 'presets':copy.deepcopy(self.s['presets']),
                'bounds':{'x':0,'y':0,'w':100,'h':100},'preview':''}

    def test_insert_collisions_reserved_ids_children_anchors_and_translation(self):
        self.card('a',x=10,y=20)
        self.runop(op='create',object={'id':'a-2','type':'dot'})
        self.runop(op='link',id='e',**{'from':{'id':'a/body','side':'left'},'to':[100,100]})
        self.make_set('s',members=['a','a-2','e'],x=0,y=0,w=100,h=100)
        entry=self.entry(); entry.update(kind='set',root='s')
        result={}; selected=operation(self.s,{'op':'insert','entry':entry,'at':[200,300]},result)
        self.assertEqual(selected, ['s-2'])
        self.assertEqual(self.s['objects']['a-3/body']['parent'], 'a-3')
        self.assertEqual(self.s['objects']['e-2']['from']['id'], 'a-3/body')
        self.assertEqual(self.s['objects']['e-2']['to'], [250,350])
        self.assertEqual((self.s['objects']['a-3']['x'],self.s['objects']['a-3']['y']), (160,270))
        self.assertEqual(self.s['objects']['s-2']['members'], ['a-3','a-2-2','e-2'])

    def test_insert_user_presets_warning_and_bad_entries(self):
        definition={'name':'badge','params':{},'items':[{'id':'r','type':'rect','w':10,'h':10}]}
        self.runop(op='define',preset=definition)
        self.runop(op='create',object={'id':'b','type':'badge'})
        entry=self.entry(); self.s=fresh()
        self.runop(op='insert',entry=entry)
        self.assertEqual(self.s['presets']['badge'],definition)
        modified=copy.deepcopy(definition); modified['items'][0]['w']=20
        self.runop(op='define',preset=modified)
        result={}; operation(self.s,{'op':'insert','entry':entry},result)
        self.assertEqual(result['warnings'],['kept existing preset badge'])
        for bad in [{'format':'bad'}, {'objects':{'x':{'id':'x','type':'unknown'}}},
                    {'bounds':{'x':0}}, {'presets':{}}]:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                self.runop(op='insert',entry={**entry,**bad})

    def test_absolute_move_map_moves_exact_keys_in_parent_frames(self):
        self.runop(op='create',items=[{'id':'g','type':'group'}, {'id':'a','type':'dot'}, {'id':'b','type':'dot'}])
        self.runop(op='reparent',select='a',into='g')
        self.make_set(members=['g','b'],x=1,y=2,w=100,h=100)
        selected=self.runop(op='move',to={'g':[10,20], 'a':[3,4,5], 's':[30,40]})
        self.assertEqual(set(selected),{'g','a','s'})
        self.assertEqual((self.s['objects']['g']['x'],self.s['objects']['a']['x'],self.s['objects']['b']['x']),(10,3,0))
        self.assertEqual(self.s['objects']['a']['z'],5)
        with self.assertRaisesRegex(ValueError,'match'):
            self.runop(op='move',select='g',to={'g':[1,2],'a':[1,2]})
        self.runop(op='set',select='g',props={'layout':{'type':'row'}})
        with self.assertRaisesRegex(ValueError,'layout'):
            self.runop(op='move',to={'a':[1,2]})

    def test_insert_namespace_collision_renames_parent_not_preset_child(self):
        self.card('a')
        entry=self.entry()
        self.s=fresh()
        self.runop(op='create',object={'id':'a/body','type':'dot'})
        self.runop(op='insert',entry=entry)
        self.assertEqual(self.s['objects']['a-2/body']['parent'],'a-2')
        self.assertNotIn('a',self.s['objects'])
        self.runop(op='set',select='a-2',props={'text':'still editable'})
        self.assertEqual(self.s['objects']['a-2/body']['text'],'still editable')

    def test_structural_pruning_cleans_edges_in_sets(self):
        self.card('a',title='Title')
        self.runop(op='create',object={'id':'b','type':'dot'})
        self.runop(op='link',id='edge',**{'from':'a/title','to':'b'})
        self.make_set(members=['a','b','edge'])
        self.runop(op='set',select='a',props={'title':''})
        self.assertNotIn('edge',self.s['objects'])
        self.assertEqual(self.s['objects']['s']['members'],['a','b'])
        self.runop(op='remove',select='b')
        self.assertEqual(self.s['objects']['s']['members'],['a'])

    def test_insert_into_preserves_nested_membership_and_limit(self):
        self.card('a');self.make_set('inner',members=['a'])
        self.make_set('outer',members=['inner'])
        entry=self.entry();self.s=fresh();self.make_set('target')
        self.runop(op='insert',entry=entry,into='target')
        self.assertEqual(self.s['objects']['target']['members'],['outer'])
        self.assertEqual(self.s['objects']['outer']['members'],['inner'])
        self.assertEqual(self.s['objects']['inner']['members'],['a'])
        huge=copy.deepcopy(entry)
        huge['objects']={str(n):{'id':str(n),'type':'text','text':'x'} for n in range(2001)}
        with self.assertRaisesRegex(ValueError,'2000'):
            self.runop(op='insert',entry=huge)

    def test_setless_paths_preserve_scene_bytes(self):
        import json
        self.card()
        before=json.dumps(self.s)
        self.runop(op='wait')
        self.runop(op='view',zoom=.001)
        self.assertEqual(json.dumps(self.s),before)



if __name__ == '__main__': unittest.main()
