"""Run or compile a post-processor without the editor.

    python -m gruve.shape.post run FILE_OR_FOLDER [--text TEXT] [--speed 0.2]
    python -m gruve.shape.post compile FILE_OR_FOLDER
"""
import argparse
from pathlib import Path
import sys

from .envelope import Just
from .folders import Home
from .running import run
from .world import Rehearsal


def main(argv=None):
    parser = argparse.ArgumentParser(prog='gruve.shape.post', description=__doc__.splitlines()[0])
    parser.add_argument('command', choices=('run', 'compile'))
    parser.add_argument('path', type=Path)
    parser.add_argument('--home', type=Path, help='the folder the path belongs to (default: found from the path)')
    parser.add_argument('--text', help='what was heard (default: standard input)')
    parser.add_argument('--speed', type=float, default=0.2, help='how fast the stand-in models answer')
    args = parser.parse_args(argv)
    path = args.path.resolve()
    home = Home(args.home or _home_of(path))
    graph_path = home.graph_file(path)
    if graph_path is None:
        print(f'{args.path} is not a post-processor', file=sys.stderr)
        return 2
    if args.command == 'compile':
        sys.stdout.write(home.compile(graph_path))
        return 0
    loaded = home.load(graph_path)
    for problem in loaded.problems:
        print(problem, file=sys.stderr)
    if loaded.graph is None:
        return 1
    world = Rehearsal(speed=args.speed)
    take = run(loaded.graph, Just(args.text if args.text is not None else sys.stdin.read()), world, limit=120)
    width = max(map(len, take.steps), default=0)
    print('(')
    print(f'    {"heard":<{width}} := {take.heard!r},')
    for name, step in take.steps.items():
        value = repr(step.outputs[-1]) if step.outputs else step.state
        print(f'    {name:<{width}} := {value},' + (f'  # {step.state}' if step.state not in ('done',) and step.outputs else ''))
    print(')')
    for effect in world.effects:
        print(f'would {effect.kind}: {effect.text!r}' + (f'  {effect.detail}' if effect.detail else ''))
    return 0


def _home_of(path):
    from .folders import EXAMPLES
    return EXAMPLES if EXAMPLES in [path, *path.parents] else (path if path.is_dir() else path.parent).parent


if __name__ == '__main__':
    raise SystemExit(main())
