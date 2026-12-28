"""A small synthetic profile shared by both Studio clients' tests. Never run its scripts."""
import json
import os

from . import chain


def populate(home):
    if os.path.lexists(home.root):
        if home.root.is_symlink() or any(home.root.iterdir()):
            raise ValueError('Use an empty test home for the Studio fixture')
    home.ensure()
    root = home.presets

    def program(path, body):
        path.write_text(body, encoding='utf-8')
        path.chmod(0o700)

    def order(path, stages):
        chain.manifest(path).write_text(json.dumps(dict(version=1, stages=stages)), encoding='utf-8')

    template = (root / 'cleanup-luna' / '10-cleanup.py').read_text(encoding='utf-8')
    shared = template.replace('import clean, instructions, run', 'import clean, run\nfrom pathlib import Path')
    shared = shared.replace("instructions(__file__)", "Path(__file__).with_suffix('.md').read_text(encoding='utf-8')")
    program(root / 'shared.py', shared)
    program(root / 'standalone', '#!/usr/bin/env python3\nimport sys\nsys.stdout.write(sys.stdin.read())\n')
    order(root / 'standalone', [dict(type='file', name='self'), dict(type='trim')])
    program(root / 'disguised.py', '#!/bin/sh\ncat\n')
    for name, steps in {
        'empty': [],
        'broken': [dict(type='preset', name='missing')],
        'parent': [dict(type='preset', name='cleanup-haiku'), dict(type='trim')],
    }.items():
        path = root / name
        path.mkdir(mode=0o700)
        order(path, steps)
    home.select_preset('parent')
