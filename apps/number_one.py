"""Number One in the GRUVE menu: switch it on and off, and give it an order."""
import os
from pathlib import Path
import subprocess
import time

from . import menu
from ..core.paths import listener_home
from ..core.process import detach

BIN = Path.home() / '.local/bin'
PROGRAM = BIN / 'gruve-converse'
UNIT = 'gruve-number-one'
# The words come as an argument of their own, so nothing in them can become a command. Ctrl+C ends an order, not the window.
TYPING = r'''
trap : INT
printf 'Type an order. Ctrl+D closes this window, and Number One stays on.\n\n'
while IFS= read -rep '> ' order; do
    [ -n "$order" ] && history -s -- "$order" && "$1" say -- "$order"
done
'''


def is_installed():
    return os.access(PROGRAM, os.X_OK)


def _ask(*args, timeout=5):
    return subprocess.run([str(PROGRAM), *args], capture_output=True, text=True, timeout=timeout)


def _demand(result):
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Number One did not answer')


def is_on():
    try:
        return _ask('status', timeout=2).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def _why_it_ended():
    """What it said about its last start."""
    show = subprocess.run(['systemctl', '--user', 'show', UNIT, '--value', '-p', 'InvocationID'],
                          capture_output=True, text=True, timeout=5)
    log = subprocess.run(['journalctl', '--user', f'_SYSTEMD_INVOCATION_ID={show.stdout.strip()}', '-o', 'cat', '--no-pager'],
                         capture_output=True, text=True, timeout=5)
    return log.stdout.strip() or 'It ended without saying why'


def turn_on(wait=8.0):
    # A failed one stays until somebody has read why.
    subprocess.run(['systemctl', '--user', 'reset-failed', UNIT], capture_output=True, timeout=5)
    desktop = [f'--setenv={name}={os.environ[name]}' for name in ('DISPLAY', 'XAUTHORITY') if name in os.environ]
    path = f'--setenv=PATH={BIN}{os.pathsep}{os.environ.get("PATH", os.defpath)}'
    # Its listener does not look into the older folder by itself.
    models = f"--setenv=GRUVE_LISTENER_MODELS={os.environ.get('GRUVE_LISTENER_MODELS') or listener_home() / 'models'}"
    started = subprocess.run(['systemd-run', '--user', '--quiet', f'--unit={UNIT}', path, models, *desktop, str(PROGRAM), 'on'],
                             capture_output=True, text=True, timeout=10)
    _demand(started)
    end = time.monotonic() + wait
    while not is_on():
        state = subprocess.run(['systemctl', '--user', 'is-active', UNIT], capture_output=True, text=True, timeout=5)
        if state.stdout.strip() != 'active':
            raise RuntimeError(_why_it_ended())
        if time.monotonic() > end:
            raise RuntimeError('Number One is starting, but does not answer yet')
        time.sleep(0.1)


def turn_off():
    # It may be waiting for a key or a picture to be done.
    _demand(_ask('off', timeout=15))


def _type():
    detach(['alacritty', '--title', 'Number One', '-e', 'bash', '-c', TYPING, 'number-one', str(PROGRAM)])
    return True


def _talk():
    _demand(_ask('talk'))
    return True


def _stop():
    _demand(_ask('stop'))


ON = (
    ('Type an order', 'in a small window', _type),
    ('Talk', 'ends when you are quiet', _talk),
    ('Stop what is going on', '', _stop),
    ('Turn off', '', turn_off),
)
OFF = (('Turn on', '', turn_on),)


def number_one():
    """Returns whether the menu has done its job."""
    while True:
        rows = ON if is_on() else OFF
        index = menu.choose('Number One', [f'{name:<26}{hint}'.rstrip() for name, hint, _ in rows])
        if index is None:
            return False
        if rows[index][2]():
            return True
