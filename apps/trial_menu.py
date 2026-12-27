"""A small GRUVE trial menu that leaves the ordinary shortcut and services in place."""
import json
import os
from pathlib import Path
import subprocess
import sys

from . import menu, phone_status
from .number_one import TYPING


def status(program):
    try:
        result = subprocess.run([program, 'status', '--json'], capture_output=True, text=True, timeout=2)
        if result.returncode:
            return None
        data = json.loads(result.stdout)
        return data.get('listening') or 'On · use Talk for a spoken order'
    except (OSError, subprocess.SubprocessError, ValueError, AttributeError):
        return 'Status unavailable'


def choices(folder, listening, phone):
    voice = folder / 'number-one-codex'
    editor = folder / 'gruve-node-codex'
    rows = []
    if os.access(voice, os.X_OK):
        if listening is None:
            rows.append(('Start Number One', [voice, 'try']))
        else:
            rows.extend([
                ('Stop this order or speech', [voice, 'stop']),
                ('Talk once', [voice, 'talk']),
                ('Type an order', ['alacritty', '--title', 'Number One · Codex', '-e', 'bash', '-c',
                                   TYPING, 'number-one', voice]),
                ('Turn off Number One', [voice, 'off']),
            ])
    if os.access(editor, os.X_OK):
        rows.append(('Open Python Node', [editor]))
    rows.append((f'Phone microphone · {phone}', None))
    if os.access(folder / 'gruve', os.X_OK):
        rows.append(('Other GRUVE settings', [folder / 'gruve', 'menu']))
    return rows


def main():
    folder = Path(sys.argv[0]).resolve().parent
    voice = folder / 'number-one-codex'
    while True:
        listening = status(voice) if os.access(voice, os.X_OK) else None
        phone = phone_status.status()
        rows = choices(folder, listening, phone)
        if sys.argv[1:] == ['status']:
            for label, _ in rows:
                print(label)
            return
        if sys.argv[1:]:
            raise SystemExit('Usage: gruve-menu-codex [status]')
        note = 'Say “Number One” or “Computer”. This trial can run shell commands without confirmation.'
        if listening:
            note = f'{listening}\n{note}'
        index = menu.choose('GRUVE · Codex', [label for label, _ in rows], message=note)
        if index is None:
            return
        args = rows[index][1]
        if not args:
            continue  # Refresh the phone report.
        try:
            if args == [voice, 'try']:
                # The launcher stays alive until the trial exits and restores the regular assistant.
                result = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                if result.returncode:
                    menu.error(result.stdout.strip() or 'Number One did not start.')
                return
            if args[0] == voice and args[1] in ('stop', 'talk', 'off'):
                result = subprocess.run(args, capture_output=True, text=True, timeout=20)
                if result.returncode:
                    menu.error(result.stderr.strip() or 'Number One did not answer.')
                return
            # Rofi has released keyboard focus. Give the selected program its own terminal or window.
            os.execvp(args[0], args)
        except (OSError, subprocess.SubprocessError) as error:
            menu.error(f'GRUVE: {error}')
