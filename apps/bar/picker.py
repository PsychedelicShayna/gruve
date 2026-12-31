"""Rofi picker for engine and delivery settings."""
import json

from .. import menu
from ...core.control import request
from ...core.engines import ENGINE_LABELS
from ...core.process import detach


def configure(home, runtime):
    """Keep local delivery choices available even without a controller."""
    home.ensure()
    method, preset = home.input_method(), home.preset()
    rows, actions = [], []
    try:
        catalog = request(runtime, {'command': 'engines'}, reply=2)  # Not worth a wait: the rest works without it.
    except (OSError, RuntimeError, json.JSONDecodeError):
        catalog = {'engine': None, 'engines': []}
    current = catalog['engine']
    for name in catalog['engines']:
        label = ENGINE_LABELS.get(name, name)
        rows.append(f"{'●' if name == current else '○'} engine  {label}")
        actions.append(('engine', name))
    for name in home.input_names():
        rows.append(f"{'●' if name == method else '○'} input   {name}")
        actions.append(('input', name))
    for name in [None, *home.processor_names()]:
        rows.append(f"{'●' if name == preset else '○'} preset  {name or 'none (raw transcript)'}")
        actions.append(('preset', name))
    rows.append('  open config folder')
    actions.append(('open', None))
    selected = next((actions.index(action) for action in [('engine', current), ('input', method)]
                     if action in actions), 0)
    choice = menu.choose('Dictation', rows, selected)
    if choice is None:
        return
    kind, name = actions[choice]
    try:
        if kind == 'engine':
            request(runtime, {'command': 'engine', 'name': name})
        elif kind == 'input':
            home.activate_input(name)
        elif kind == 'preset':
            home.activate_preset(name, menu.confirm_luna)
        else:
            detach(['xdg-open', str(home.root)])
    except Exception as exc:
        menu.error(f'gruve: {exc}')
        raise
