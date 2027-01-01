"""The `gruve` command: run the service and talk to it."""
import argparse
import json
import os
import sys
from pathlib import Path
from .pipeline import Home
from ..core.control import request, subscribe
from ..core.paths import DICTATION, python_path, runtime_folder, state_folder
from ..core.settings import config_path, load_config


def main():
    os.environ['PYTHONPATH'] = python_path()  # Engines and filters import this package too.
    parser = argparse.ArgumentParser(prog='gruve', epilog='`gruve speak` chooses voices and reads the selected text aloud; see `gruve speak --help`. `gruve listen` starts the always-on listener. `gruve pair` connects a phone, and `gruve link` runs its receiver. Delivery is configured by the directory holding --config: presets/, input-methods/, and the active-preset / active-input-method symlinks.')
    parser.add_argument('--runtime', type=Path, default=None)
    parser.add_argument('--config', type=Path)
    parser.add_argument('--state', type=Path)
    sub = parser.add_subparsers(dest='command', required=True)
    sub.add_parser("control", help="Run a native GRUVE voice control using JSON on stdin")
    for name in ('daemon', 'start', 'stop', 'toggle', 'status', 'subscribe'):
        sub.add_parser(name)
    keys = sub.add_parser('keys', help='Check stored API keys without displaying them, or enter one privately')
    key_actions = keys.add_subparsers(dest='operation')
    key_actions.add_parser('list', help='List provider names and local key status')
    enter = key_actions.add_parser('set', help='Read a single key from a hidden prompt or standard input')
    enter.add_argument('provider')
    migrate = sub.add_parser('migrate', help='Show the move into GRUVE folders. Add --apply when idle.')
    migrate.add_argument('--apply', action='store_true')
    graphs = sub.add_parser('migrate-graphs', help='Show how earlier graphs and loose files move into folders, graphs as '
                                                   '<folder>/main.graph.py, and how earlier nodes and cleaners are '
                                                   'rewritten. Add --apply to convert them.')
    graphs.add_argument('--apply', action='store_true')
    graphs.add_argument('--nodes', action='store_true', help='Instead, show which Python cleaners can become graphs of nodes '
                                                            'that send the same request. Add --apply to draw them.')
    sub.add_parser('cancel', help='End a listener recording at once and deliver nothing')
    post = sub.add_parser('post', help='Run a Python post-processor on stdin without pasting')
    post.add_argument('file', type=Path)
    post.add_argument('--trace', action='store_true', help='Print the intermediate values as JSON')
    hold = sub.add_parser('hold', help='Keep a stopped dictation in history and release the next paste')
    hold.add_argument('id', type=int, help='Queue number from gruve status')
    for command, help_text in (('menu', 'Open GRUVE voice controls'),
                               ('configure', 'Choose provider, mode, model and capture controls'),
                               ('filters', 'Select or edit the active pipeline')):
        picker = sub.add_parser(command, help=help_text)
        picker.add_argument('--classic', action='store_true', help='Use the classic rofi picker')
        if command == "menu":
            from .native import PAGES
            picker.add_argument("--page", choices=PAGES, help="Open a native controls page")
            picker.add_argument("--profile", help="Show this post-processor on the Studio page")
    studio = sub.add_parser('studio', help='Edit a pipeline in Filter Studio')
    studio.add_argument('name')
    studio.add_argument('--python', action='store_true', help='Open the Python node editor')
    from importlib.util import find_spec
    if find_spec('gruve.apps.hub'):
        sub.add_parser('revert', help='Return to the previous desktop installation')
    history = sub.add_parser('history', help='List, copy or clear local dictation history')
    actions = history.add_subparsers(dest='operation')
    actions.add_parser('on', help='Save new dictation results locally')
    actions.add_parser('off', help='Stop saving new results, including last-transcript.txt')
    actions.add_parser('status', help='Show whether new results are being saved')
    actions.add_parser('unsent', help='List unsent results in service memory without printing their text')
    recover = actions.add_parser('copy-unsent', help='Copy an unsent result to the clipboard')
    recover.add_argument('id')
    recover.add_argument('--raw', action='store_true', help='Use the original words')
    forget = actions.add_parser('discard-unsent', help='Forget one unsent result in memory')
    forget.add_argument('id')
    actions.add_parser('clear', help='Remove all saved history entries')
    copy = actions.add_parser('copy', help='Copy an entry to the clipboard by its id')
    copy.add_argument('id')
    copy.add_argument('--raw', action='store_true', help='Use the transcript before filters')
    method = sub.add_parser('input', help='Show or select the active input method')
    method.add_argument('name', nargs='?')
    preset = sub.add_parser('preset', help='Show or select the active preset; "none" delivers the raw transcript')
    preset.add_argument('name', nargs='?')
    preset.add_argument('--current', action='store_true',
                        help='Also change the foreground recording if the affected steps have not begun')
    preset.add_argument('--allow-action', action='store_true',
                        help='Allow the selected final command when using --current')
    preset.add_argument('--allow-luna', action='store_true',
                        help='Allow the selected Luna pipeline to send transcript text to OpenAI')
    for name in ('retry-pause', 'retry-resume', 'retry-status'):
        sub.add_parser(name, help='Pause/resume/inspect the engine transcription retry loop (local flag, no controller needed)')
    shutdown = sub.add_parser('shutdown')
    shutdown.add_argument('--timeout', type=float, default=180, help='Server drain budget in seconds (default: 180)')
    engine = sub.add_parser('engine')
    engine.add_argument('name')
    usage = sub.add_parser('usage')
    usage.add_argument('json', help='Optional usage object, e.g. input_tokens/output_tokens')
    args = parser.parse_args()
    try:
        if args.command == 'post':
            import asyncio
            from ..post.files import is_graph, program
            from ..post.worker import execute, output
            entry = args.file.resolve(strict=True)
            # A graph may use files next to its folder, but nothing further away. One in the library may use the
            # whole library, as in a dictation, and the user's own nodes beside it.
            library = ((args.config or config_path()).parent / 'presets').resolve()
            root = entry.parent.parent if is_graph(entry) else entry.parent
            plan = program(library if is_graph(entry) and entry.is_relative_to(library) else root, entry)
            reply = asyncio.run(execute(plan, sys.stdin.read(), trace=args.trace))
            if args.trace:
                print(json.dumps(reply, ensure_ascii=False, indent=2))
            elif (text := output(reply)) is not None:
                sys.stdout.write(text)
            return 0
        if args.command == 'migrate':
            from .migrate import migrate
            for line in migrate(apply=args.apply, runtime=args.runtime):
                print(line)
            return 0
        if args.command == 'migrate-graphs' and args.nodes:
            from ..nodes import redraw
            home = Home((args.config or config_path()).parent)
            found = redraw.review(home)
            for item in found:
                print(f"{item.folder.name} · {item.script.name} becomes nodes: {item.prompt} to {item.model}")
            if not found:
                print('No Python post-processor here can be drawn as nodes.')
            elif args.apply:
                print(f'Drawn. The Python files are in {redraw.apply(home, found)}.')
            else:
                print('Nothing was changed. Add --apply to draw them.')
            return 0
        if args.command == 'migrate-graphs':
            from ..post import migrate as graphs
            home = Home((args.config or config_path()).parent)
            moves = graphs.plan(home)
            for move in moves:
                print(move.describe(home.presets))
            blocked = any(move.conflict for move in moves)
            if not moves:
                print('Every post-processor is already a folder.')
            elif args.apply and not blocked:
                graphs.apply(home, moves, layouts=state_folder() / 'studio-layouts')
                print('Moved.')
            # Then the code inside the folders: earlier nodes and cleaners, file by file.
            changes = graphs.review(home)
            for change in changes:
                print(change.describe(home.presets))
            if not changes:
                print('No file uses the earlier names.')
            elif args.apply and not blocked:
                kept = graphs.rewrite(home, changes)
                print(f'Rewritten. The files as they were are in {kept}.' if kept else 'No file could be rewritten.')
            if not args.apply and (moves or any(change.text is not None for change in changes)):
                print('Nothing was changed. Add --apply to convert.')
            elif blocked:
                print('Nothing was changed. Sort out what cannot be converted first.')
            return int(any(move.conflict for move in moves))
        # An ambiguous profile must never disable the stop key. Socket
        # commands, including shutdown, need no persistent folders.
        args.runtime = args.runtime or runtime_folder(DICTATION)
        if (args.command in ('daemon', 'menu', 'control', 'configure', 'filters', 'studio', 'input', 'preset')
                or args.command == 'history' and args.operation in ('on', 'off', 'status')):
            args.config = args.config or config_path()
            home = Home(args.config.parent)
        if args.command in ('daemon', 'menu', 'control', 'configure', 'filters', 'history'):
            args.state = args.state or state_folder()/'selection.json'
        if args.command == 'control':
            from .native import run
            return run(args, home)
        if args.command in ('keys', 'daemon'):
            from ..core.paths import check_installation
            check_installation()
        if args.command == 'keys':
            from ..core.signin import keys
            if args.operation == 'set':
                return keys.main(['--direct', args.provider])
            for provider, status in keys.availability().items():
                print(f'{provider:<14} {status}')
            return 0
        if args.command in ('retry-pause', 'retry-resume', 'retry-status'):
            from ..transcribe.retries import retry_paused_file
            flag = retry_paused_file()
            if args.command == 'retry-pause':
                flag.parent.mkdir(parents=True, exist_ok=True)
                flag.touch()
                print('transcription retry paused; the loop sleeps and keeps the recording')
            elif args.command == 'retry-resume':
                flag.unlink(missing_ok=True)
                print('transcription retry resumed')
            else:
                print('paused' if flag.exists() else 'active')
            return 0
        if args.command == 'history':
            from .history import History
            history = History(args.state)
            if args.operation in ('on', 'off', 'status'):
                enabled = history.configure(home, args.runtime, {'on': True, 'off': False}.get(args.operation))
                print('Saving new dictation history' if enabled else 'History off for new dictations')
            elif args.operation == 'unsent':
                result = request(args.runtime, {'command': 'status'}, reply=5)
                if 'unsent' not in result:
                    raise ValueError('Restart the older GRUVE service to see unsent results')
                print(json.dumps(result['unsent'], indent=2))
            elif args.operation == 'copy-unsent':
                from ..deliver.desktop import copy_clipboard
                row = request(args.runtime, dict(command='unsent-text', id=args.id, raw=args.raw), reply=5)
                copy_clipboard(row['text'])
            elif args.operation == 'discard-unsent':
                request(args.runtime, dict(command='discard-unsent', id=args.id), reply=5)
            elif args.operation == 'clear':
                history.clear()
            elif args.operation == 'copy':
                history.copy(args.id, raw=args.raw)
            else:
                print(json.dumps(history.recent(), ensure_ascii=False, indent=2))
        elif args.command == 'daemon':
            import asyncio
            from .ordered import OrderedController
            home.ensure()
            asyncio.run(OrderedController(load_config(args.config), args.runtime, args.state, home.root).serve())
        elif args.command == 'subscribe':
            subscribe(args.runtime)
        elif args.command in ('menu', 'configure', 'filters'):
            from ..apps.controls import launch
            return launch(args, home)
        elif args.command == 'studio':
            from ..apps.filter_studio.studio import open_editor
            open_editor(home, args.name, python_node=args.python)
        elif args.command == 'revert':
            from ..apps.hub import revert
            revert()
        elif args.command == 'input':
            home.ensure()
            if args.name:
                home.activate_input(args.name)
            print(home.input_method())
        elif args.command == 'preset':
            home.ensure()
            if args.current:
                if not args.name:
                    raise ValueError('Choose a pipeline name or none for --current')
                from . import choices
                current = request(args.runtime, {'command': 'status'}, reply=5).get('recording_plan')
                choice = choices.review(home, None if args.name == 'none' else args.name)
                change = choices.command(home, choice, current=current,
                                         allow_luna=args.allow_luna, allow_action=args.allow_action,
                                         keep_delivery=True)
                receipt = request(args.runtime, change)
                print(json.dumps(receipt, ensure_ascii=False, indent=2))
                return 0
            if args.name:
                def approved(stage):
                    if not args.allow_luna:
                        raise ValueError(f'{stage.disclosure()} Select again with --allow-luna to accept.')
                    return True
                home.activate_preset(args.name, approved)
            print(home.preset() or 'none')
        else:
            data = {'command': args.command}
            if args.command == 'engine':
                data['name'] = args.name
            if args.command == 'hold':
                data['id'] = args.id
            if args.command == 'usage':
                data['usage'] = json.loads(args.json)
            if args.command == 'shutdown':
                data['timeout'] = args.timeout
            print(json.dumps(request(args.runtime, data), indent=2))
    except (Exception, KeyboardInterrupt) as exc:
        print(f'gruve: {str(exc) or "interrupted"}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
