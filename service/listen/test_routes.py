"""Checks for the routes that come with GRUVE."""
import importlib
import io
import os
import tempfile
import tomllib
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest.mock import patch

from . import routes
from ...shape.styles.rewrite import STYLES


class RouteTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        environment = patch.dict(os.environ, GRUVE_LISTENER_HOME=directory.name)
        environment.start()
        self.addCleanup(environment.stop)

    def test_every_choice_is_understood_by_its_module(self):
        self.assertEqual({route.config_path for route in routes.discover_routes()}, set(routes.BUILT_IN.glob('*.toml')))
        for choice in routes.route_choices():
            with self.subTest(route=choice.route.route_id, preset=choice.preset):
                _, _, _, module, *arguments = routes.route_command(choice.route, choice.preset, self.home / 'socket')
                parsed = importlib.import_module(module).parse_args(arguments)
                self.assertTrue(parsed.forever)  # Else the check whether it is ready would use it up.

    def test_the_rewriting_presets_name_styles_that_exist(self):
        styles = tomllib.loads(STYLES.read_text())
        for preset, values in routes.route_from_config(routes.BUILT_IN / 'rewrite.toml').presets.items():
            with self.subTest(preset):
                self.assertIn(values['style'], styles['styles'])
                self.assertIn(values.get('profile', styles['defaults']['profile']), styles['profiles'])

    def test_an_installed_route_replaces_one_of_ours_that_was_already_chosen(self):
        routes.set_active_route(next(route for route in routes.discover_routes() if route.route_id == 'dictation'))
        own = self.home / 'routes/dictation'
        own.mkdir(parents=True)
        (own / 'main.py').touch()
        (own / 'route.toml').write_text('[route]\nid = "dictation"\n[arguments]\naction = ["type"]\n')
        chosen, preset = routes.read_active_route()
        self.assertEqual(routes.route_command(chosen, preset, Path('s'))[1:],
                         [str(own.resolve() / 'main.py'), '--socket', 's', '--action', 'type'])

        self.assertEqual(routes.find_choice('dictation:paste', routes.route_choices()).route.config_path, own.resolve() / 'route.toml')

    def test_keeps_the_choice_when_the_checkout_has_moved(self):
        folder = self.home / 'routes'
        folder.mkdir()
        (folder / 'active-preset').write_text('narikiri\n')
        (folder / 'active.toml').symlink_to('/an/old/checkout/service/listen/routes/rewrite.toml')
        chosen, preset = routes.read_active_route()
        self.assertEqual((chosen.config_path, preset), (routes.BUILT_IN / 'rewrite.toml', 'narikiri'))
        (folder / 'active.toml').unlink()
        own = folder / 'mine-too'
        own.mkdir()
        (own / 'route.toml').write_text('[route]\nid = "another-name"\nmodule = "json"\n')
        (folder / 'active.toml').symlink_to('/an/old/routes/mine-too/route.toml')
        self.assertEqual(routes.read_active_route()[0].route_id, 'another-name')
        (folder / 'active.toml').unlink()
        (folder / 'active.toml').symlink_to('/an/old/routes/mine/route.toml')
        with redirect_stderr(io.StringIO()) as said:
            chosen, preset = routes.read_active_route()
        self.assertEqual((chosen.route_id, preset), ('dictation', 'paste'))
        self.assertIn('mine/route.toml is gone', said.getvalue())

    def test_finds_a_route_with_and_without_a_preset(self):
        choices = routes.route_choices()
        for spec, found in (('dictation:print', ('dictation', 'print')), ('dictation', ('dictation', 'paste'))):
            choice = routes.find_choice(spec, choices)
            self.assertEqual((choice.route.route_id, choice.preset), found)
        for spec in ('dictation:nothing', 'nothing'):
            with self.assertRaisesRegex(KeyError, 'no route .* available: .*dictation:paste'):
                routes.find_choice(spec, choices)

    def test_pastes_until_something_else_is_chosen(self):
        chosen, preset = routes.read_active_route()
        self.assertEqual((chosen.route_id, preset), ('dictation', 'paste'))


if __name__ == '__main__':
    unittest.main()
