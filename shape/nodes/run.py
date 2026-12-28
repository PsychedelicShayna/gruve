"""Runs a post-processor: the words come in on stdin, and the graph decides what happens to them.

    echo "um so hello" | gruve-post-processors run everyday.py
    echo "um so hello" | gruve-post-processors run --for-real

Without --for-real it is a rehearsal: nothing is pasted, sent or written, and what would have
happened is listed on stderr. What the graph gives back is written to stdout. The exit code is 1 if
the words went nowhere, so whoever started it still knows to keep them.

`--events` is for the canvas: one JSON object on stdin, and one for each thing that happens on stdout.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import sys

from . import loading, running, world
from .shelf import Shelf


def find_node(module, name, path):
    nodes = {key: value for key, value in vars(module).items()
             if isinstance(value, running.Node) and value.function.__module__ == module.__name__}
    if name:
        if name not in nodes:
            raise loading.CannotLoad(f'{path.name} has no node called {name}')
        return nodes[name]
    if not nodes:
        raise loading.CannotLoad(f'{path.name} has no nodes. Put @node above a function')
    return nodes.get(path.stem.replace('-', '_')) or list(nodes.values())[-1]


def explain(problem, path):
    if isinstance(problem, SyntaxError):
        return f'{problem.msg} ({Path(problem.filename or path).name}, line {problem.lineno})'
    if isinstance(problem, (loading.CannotLoad, FileNotFoundError)):
        return str(problem)
    return f'{type(problem).__name__}: {problem}'


def go(path, name, said, home, for_real, tell=None, pretend=None, haste=1.0):
    where = world.ForReal(home) if for_real else world.Rehearsal(haste)
    node = find_node(loading.load(path, home), name, path)
    return running.run(node, said, world=where, tell=tell, pretend=pretend)


def main(arguments=None, home=None, prepare=None):
    """`prepare` fills a folder that is not there yet."""
    parser = argparse.ArgumentParser(prog='gruve-post-processors run', description=__doc__.partition('\n')[0])
    parser.add_argument('file', nargs='?', help='A file in your folder, or file:node for one node in it. '
                        'Without it, the one that is marked “In use” in the window')
    parser.add_argument('--home', type=Path, default=home, help='Your folder of post-processors')
    parser.add_argument('--for-real', action='store_true', help='Paste, write and ask models')
    parser.add_argument('--events', action='store_true', help=argparse.SUPPRESS)
    options = parser.parse_args(arguments)
    if prepare and options.home:
        prepare(options.home)
    chosen = options.file or options.home and Shelf(options.home).recall('state').get('in_use')
    if not chosen:
        parser.error('say which file to run, or mark one as “In use” in the window')
    file, _, name = chosen.partition(':')
    path = Path(file) if Path(file).is_absolute() or not options.home else options.home / file
    home = Path(os.path.abspath(options.home or path.parent))

    if options.events:
        # Whatever a node prints goes to stderr, so it cannot be taken for an event.
        out, sys.stdout = sys.stdout, sys.stderr

        def tell(event):
            print(json.dumps(event, ensure_ascii=False, default=str), file=out, flush=True)

        asked = json.loads(sys.stdin.readline())
        running.texts.update(asked.get('drafts') or {})
        try:
            outcome = go(
                path, name, asked['said'], home, options.for_real, tell, asked.get('pretend'), asked.get('haste', 1)
            )
        except Exception as problem:
            tell({'is': 'broken', 'at': '', 'text': explain(problem, path)})
        else:
            tell(
                {
                    'is': 'over',
                    'at': '',
                    'lost': outcome.is_lost,
                    'failures': outcome.failures,
                    'values': {
                        pin: [running.preview(item.value) for item in items] for pin, items in outcome.values.items()
                    },
                }
            )
        out.flush()
        os._exit(0)  # Do not wait for what nobody wants any more, such as a request that hangs.

    try:
        outcome = go(path, name, sys.stdin.read(), home, options.for_real)
    except Exception as problem:
        print(explain(problem, path), file=sys.stderr)
        return 1
    for at, reason in outcome.failures:
        print(f'{at or path.name}: {reason}', file=sys.stderr)
    if not options.for_real:
        for kind, text in outcome.acts:
            print(f'would {kind}: {text}', file=sys.stderr)
    for envelopes in outcome.values.values():
        for envelope in envelopes:
            sys.stdout.write(str(envelope.value))
    sys.stdout.flush()
    os._exit(1 if outcome.is_lost else 0)


if __name__ == '__main__':
    raise SystemExit(main())
