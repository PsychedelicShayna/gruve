"""Use a post-processor without the editor.

    gruve-post run FILE            text on standard input, what it pastes on standard output
    gruve-post run FILE --test     models are stand-ins, and nothing is pasted, logged or run
    gruve-post use FILE FOLDER     write the two files that let GRUVE dictation run FILE
"""
import argparse
import contextlib
from pathlib import Path
import sys

from .daily import Unusable, failures, take, write_bridge
from .world import Live, Rehearsal


def main(argv=None):
    parser = argparse.ArgumentParser(prog='gruve-post', description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest='command', required=True)
    run = commands.add_parser('run', help='text on standard input, what it pastes on standard output')
    run.add_argument('file', type=Path)
    run.add_argument('--text', help='the text, instead of standard input')
    run.add_argument('--test', action='store_true', help='stand-in models; nothing is pasted, logged or run')
    run.add_argument('--trace', action='store_true', help='what every node gave, on standard error')
    use = commands.add_parser('use', help='write the two files that let GRUVE dictation run FILE')
    use.add_argument('file', type=Path)
    use.add_argument('folder', type=Path, help='the folder GRUVE keeps its post-processors in')
    for command in (run, use):
        command.add_argument('--home', type=Path, help='the folder of your post-processors, if FILE is in a folder '
                                                       'inside it and uses names from above (default: where FILE is)')
    args = parser.parse_args(argv)
    try:
        if args.command == 'use':
            for path in write_bridge(args.file, args.folder, args.home):
                print(path)
            return 0
        world = Rehearsal(speed=0) if args.test else Live(sys.stdout)
        # Standard output is for what the post-processor pastes. What its Python prints goes beside it.
        with contextlib.redirect_stdout(sys.stderr):
            done, _ = take(args.file, args.home, args.text if args.text is not None else sys.stdin.read(), world)
    except (Unusable, OSError) as error:
        print(error, file=sys.stderr)
        return 2
    if args.test or args.trace:
        out = sys.stdout if args.test else sys.stderr
        width = max(map(len, ['heard', *done.steps]))
        print(f'{"heard":<{width}} := {done.heard!r}', file=out)
        for name, step in done.steps.items():
            print(f'{name:<{width}} := {step.outputs[-1]!r}' if step.outputs else f'{name:<{width}}    {step.state}', file=out)
        for effect in world.effects if args.test else ():
            print(f'would {effect.kind} {effect.text!r}', file=out)
    for line in failures(done):
        print(line, file=sys.stderr)
    return 1 if failures(done) and not args.test and world.pasted is None else 0


if __name__ == '__main__':
    raise SystemExit(main())
