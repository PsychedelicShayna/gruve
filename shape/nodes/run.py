"""Runs a post-processor: the words come in on stdin, and what the graph makes of them goes to stdout.

    echo "um so hello" | gruve-post-processors run everyday.py

It does what it says: it adds to files, speaks, and asks models. Only the window is left to you: what
the graph pastes is what is written to stdout. If it means nothing to come out, nothing is written.
If something went wrong and nothing came out because of it, the exit code is 1.

With --rehearse nothing is added, spoken or asked. What would have happened is listed on stderr.

`--events` is for the canvas: one JSON object on stdin, and one for each thing that happens on stdout.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import signal
import sys

from . import loading, running
from .shelf import OWN
from .world import World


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


def open_result():
    """A way out for the result alone. Whatever else is printed, also by a program that a node starts, is no result."""
    out = open(os.dup(1), 'w', encoding='utf-8')
    os.dup2(2, 1)
    return out


def go(path, name, said, home, world, tell=None):
    def stop(*_):
        world.stop()
        os._exit(143)

    signal.signal(signal.SIGTERM, stop)
    if not path.is_file():
        raise FileNotFoundError(f'There is no file {path}')
    return running.run(find_node(loading.load(path, home), name, path), said, world=world, tell=tell)


def follow(path, name, home, out):
    """Run it for the canvas, which wants to know everything that happens."""
    def tell(event):
        print(json.dumps(event, ensure_ascii=False, default=str), file=out, flush=True)

    asked = json.loads(sys.stdin.readline())
    running.texts.update(asked.get('drafts') or {})
    try:
        world = World(home, does=False, asks=bool(asked.get('asks')))
        outcome = go(path, name, asked['said'], home, world, tell)
    except Exception as problem:
        tell({'is': 'broken', 'at': '', 'text': explain(problem, path)})
    else:
        tell({'is': 'over', 'at': '', 'words': outcome.words, 'problem': outcome.problem})


def rehearse(event):
    """Say what would have been done outside."""
    if event['is'] == 'act' and event['act'] != 'paste':
        print(f'would {event["act"]}: {event["text"]}', file=sys.stderr)
    elif event['is'] == 'made' and (facts := event.get('facts', {})).get('not_asked'):
        print(f'not asked: {facts.get("program") or facts.get("model")}', file=sys.stderr)


def find_place(file, given, usual):
    """The file and the folder that it belongs to, as someone in a shell means them.

    Like for any program, a file is looked for where they are, and only then in the usual folder. The
    window leaves its own small folder in every home, so that tells which one a file belongs to.
    """
    path = Path(os.path.abspath(given / file if given else file))
    if not path.is_file() and usual and not given:
        path = Path(os.path.abspath(usual / file))
    return path, Path(os.path.abspath(
        given or next((folder for folder in path.parents if (folder / OWN).is_dir()), None)
        or (usual if usual and path.is_relative_to(os.path.abspath(usual)) else path.parent)))


def main(arguments=None, home=None):
    """`home` is the folder that is meant if nothing else is said."""
    parser = argparse.ArgumentParser(prog='gruve-post-processors run', description=__doc__.partition('\n')[0])
    parser.add_argument('file', help='A file in your folder, or file:node for one node in it')
    parser.add_argument('--home', type=Path, help='The folder that the paths in it begin at')
    parser.add_argument('--rehearse', action='store_true',
                        help='Do nothing outside, and ask no model or program. Only say what')
    parser.add_argument('--events', action='store_true', help=argparse.SUPPRESS)
    options = parser.parse_args(arguments)
    file, _, name = options.file.partition(':')
    path, home = find_place(file, options.home, home)
    out, code, is_real = open_result(), 0, not options.rehearse
    if options.events:
        follow(path, name, home, out)
    else:
        try:
            outcome = go(path, name, sys.stdin.read(), home, World(home, does=is_real, asks=is_real),
                         None if is_real else rehearse)
        except Exception as problem:
            print(explain(problem, path), file=sys.stderr)
            return 1
        for at, reason in outcome.failures:
            print(f'{at or path.name}: {reason}', file=sys.stderr)
        out.write(outcome.words + '\n' * (out.isatty() and bool(outcome.words)))
        code = 1 if outcome.problem else 0
    for stream in out, sys.stdout, sys.stderr:
        stream.flush()
    os._exit(code)  # Do not wait for what nobody wants any more, such as a request that hangs.


if __name__ == '__main__':
    raise SystemExit(main())
