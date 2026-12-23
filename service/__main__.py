"""The `gruve` command: run the service and talk to it."""
import argparse
import asyncio
import json
import os
import sys
from pathlib import Path
from .pipeline import Home
from ..core.control import request, subscribe
from ..core.paths import state_home
from ..core.settings import config_path, load_config


def main():
    # Engines and filters import this package too. An empty entry would add their current folder.
    package = str(Path(__file__).resolve().parents[1]/'core/python')
    others = [path for path in os.environ.get('PYTHONPATH', '').split(os.pathsep) if path and path != package]
    os.environ['PYTHONPATH'] = os.pathsep.join([package, *others])
    parser = argparse.ArgumentParser(prog='gruve', epilog='Delivery is configured by the directory holding --config: presets/, input-methods/, and the active-preset / active-input-method symlinks.')
    parser.add_argument('--runtime', type=Path, default=Path(os.environ.get('XDG_RUNTIME_DIR', f'/tmp/bnuuy-stt-{os.getuid()}'))/'bnuuy-stt')
    parser.add_argument('--config', type=Path, default=config_path())
    parser.add_argument('--state', type=Path, default=state_home()/'bnuuy-stt/selection.json')
    sub = parser.add_subparsers(dest='command', required=True)
    for name in ('daemon', 'start', 'stop', 'toggle', 'status', 'subscribe'):
        sub.add_parser(name)
    sub.add_parser('cancel', help='End a listener recording at once and deliver nothing')
    sub.add_parser('bar', help='i3blocks persistent block: left click opens the config folder, right click cycles the input method, scroll cycles presets, middle click configures')
    sub.add_parser('configure', help='rofi picker for the engine, input method and preset')
    sub.add_parser('filters', help='Manage dictation filters and generate or edit stages with a prompt')
    method = sub.add_parser('input', help='Show or select the active input method')
    method.add_argument('name', nargs='?')
    preset = sub.add_parser('preset', help='Show or select the active preset; "none" delivers the raw transcript')
    preset.add_argument('name', nargs='?')
    for name in ('retry-pause', 'retry-resume', 'retry-status'):
        sub.add_parser(name, help='Pause/resume/inspect the engine transcription retry loop (local flag, no controller needed)')
    shutdown = sub.add_parser('shutdown')
    shutdown.add_argument('--timeout', type=float, default=180, help='Server drain budget in seconds (default: 180)')
    engine = sub.add_parser('engine')
    engine.add_argument('name')
    usage = sub.add_parser('usage')
    usage.add_argument('json', help='Optional usage object, e.g. input_tokens/output_tokens')
    args = parser.parse_args()
    home = Home(args.config.parent)
    try:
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
        if args.command == 'daemon':
            from .controller import Controller
            home.ensure()
            asyncio.run(Controller(load_config(args.config), args.runtime, args.state, home.root).serve())
        elif args.command == 'subscribe':
            subscribe(args.runtime)
        elif args.command == 'bar':
            from ..apps.bar.indicator import Bar
            Bar(args.runtime, home, [sys.executable, '-P', '-m', 'gruve.service', '--runtime', str(args.runtime),
                                     '--config', str(args.config), 'configure']).run()
        elif args.command == 'configure':
            from ..apps.bar.picker import configure
            configure(home, args.runtime)
        elif args.command == 'filters':
            from ..apps.filter_studio.manage import manage
            manage(home)
        elif args.command == 'input':
            home.ensure()
            if args.name:
                home.select_input(args.name)
            print(home.input_method())
        elif args.command == 'preset':
            home.ensure()
            if args.name:
                home.select_preset(args.name)
            print(home.preset() or 'none')
        else:
            data = {'command': args.command}
            if args.command == 'engine':
                data['name'] = args.name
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
