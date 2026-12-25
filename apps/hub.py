"""The GRUVE menu: every setting in one place, each row showing what is selected now."""
import json
import os
from pathlib import Path
import re
import subprocess
import time

from . import menu, number_one
from ..core.control import request
from ..core.engines import ENGINE_LABELS
from ..core.paths import DICTATION, SPEECH, runtime_folder, state_home
from ..core.process import detach
from ..transcribe.dictation.engine import show_words

BIN = Path.home() / '.local/bin'
SOUNDS = 'gruve-sound-follow.service'
SERVICES = ('gruve.service', 'gruve-voices.service', 'gruve-speak.service')
RECEIVER = 'voiceportald.service'


def _systemctl(*args, timeout=20):
    return subprocess.run(['systemctl', '--user', '--no-pager', *args], capture_output=True, text=True, timeout=timeout)


def _dictation(runtime):
    try:
        return request(runtime, {'command': 'engines'}, reply=2)
    except (OSError, RuntimeError, json.JSONDecodeError):
        return None


def _voice():
    try:
        choice = request(runtime_folder(SPEECH), {'command': 'indicator'}, connect=2, reply=2)['choice']
    except (OSError, RuntimeError, KeyError, json.JSONDecodeError):
        return 'not running'
    place, _, name = choice.partition(':')
    if name == 'phonon-31m':
        return 'Phonon'
    return f'{name} · {"xAI" if place == "xai" else "Kokoro"}'


def phone(line, age):
    """What the receiver's last report, `age` seconds old, says about the phone."""
    counts = dict(re.findall(r'(\w+)=(\d+)', line))
    if age > 45 or not int(counts.get('frames', 0)):
        return 'not sending'
    if int(counts.get('rejected', 0)) > 100:
        return 'two apps are sending, close one'
    return 'sending audio to this PC'


def _phone():
    result = subprocess.run(['journalctl', '--user', '-u', RECEIVER, '-n', '1', '-o', 'json', '--no-pager'],
                            capture_output=True, text=True, timeout=5)
    try:
        entry = json.loads(result.stdout)
        return phone(entry['MESSAGE'], time.time() - int(entry['__REALTIME_TIMESTAMP']) / 1e6)
    except (ValueError, KeyError, TypeError):
        return 'unknown'


def _pick(title, names, labels, current):
    """The chosen name, or None if nothing was chosen."""
    rows = [f"{'●' if name == current else '○'} {label}" for name, label in zip(names, labels)]
    index = menu.choose(title, rows, names.index(current) if current in names else 0)
    return None if index is None else (names[index],)


def _engine(home, runtime):
    catalog = _dictation(runtime)
    if catalog is None:
        raise RuntimeError('The dictation service is not running. Choose Restart in the menu.')
    names = sorted(catalog['engines'], key=lambda name: not name.startswith('segments'))  # The fastest first.
    if chosen := _pick('Speech to text', names, [ENGINE_LABELS.get(n, n) for n in names], catalog['engine']):
        request(runtime, {'command': 'engine', 'name': chosen[0]})


def _cleanup(home, runtime):
    names = [None, *home.preset_names()]
    if chosen := _pick('Clean-up', names, [n or 'none, exactly what was heard' for n in names], home.preset()):
        home.select_preset(chosen[0])


def _paste(home, runtime):
    names = home.input_names()
    if chosen := _pick('Paste with', names, names, home.input_method()):
        home.select_input(chosen[0])


def _filters(home, runtime):
    from .filter_studio.manage import manage
    manage(home)


def _show_words(home, runtime):
    flag = show_words()
    if flag.exists():
        flag.unlink()
    else:
        flag.touch(mode=0o600)


def _sounds_on():
    return _systemctl('is-active', SOUNDS).returncode == 0


def _sounds(home, runtime):
    result = _systemctl('disable' if _sounds_on() else 'enable', '--now', SOUNDS)
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Could not change the sounds')


def _choose_voice(home, runtime):
    result = subprocess.run([str(BIN / 'gruve'), 'speak', 'select'], capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Could not change the voice')


def _copy_last(home, runtime):
    text = (state_home() / DICTATION / 'last-transcript.txt').read_bytes()
    subprocess.run(['xclip', '-selection', 'clipboard'], input=text, check=True, timeout=5,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def _pair(home, runtime):
    # The code is private and lives for 90 seconds; the window stays so that the result can be read.
    detach(['alacritty', '--title', 'Pair a phone', '-e', 'sh', '-c',
            '"$1" pair; printf "\\nPress Enter to close. "; read -r _', 'sh', str(BIN / 'gruve')])


def _canvas(home, runtime):
    detach([str(BIN / 'gruve-canvas')])


def _number_one(home, runtime):
    return number_one.number_one()


def _restart(home, runtime):
    state = request(runtime, {'command': 'status'}, reply=2)['state'] if _dictation(runtime) else 'idle'
    if state not in ('idle', 'error'):
        raise RuntimeError('A dictation is running. Finish it first.')
    result = _systemctl('restart', *SERVICES, timeout=60)
    if result.returncode:
        raise RuntimeError(result.stderr.strip())


def revert():
    """Leave GRUVE. Runs on its own, because it replaces the very program that started it."""
    program = BIN / 'gruve-switch'
    if not (BIN / '../lib/gruve/undo').exists():
        raise RuntimeError('Nothing to go back to: the old system is not saved here')
    if number_one.is_installed() and number_one.is_on():
        number_one.turn_off()  # The old system has no way to do this.
    subprocess.run(['systemd-run', '--user', '--collect', '--quiet', '--unit=gruve-revert', 'sh', '-c',
                    'if out=$("$1" undo 2>&1); then notify-send "GRUVE" "Back on the old system."; '
                    'else printf "%s\\n" "$out"; notify-send -u critical "GRUVE could not go back" "$out"; exit 1; fi',
                    'sh', str(program)], check=True, timeout=10)


def _revert(home, runtime):
    if menu.choose('Go back?', ['Stay on GRUVE', 'Go back to the old system'],
                   message='Dictation, voices, bar and keys all return to how they were. Settings are kept.') == 1:
        revert()
        return True


def _rows(home, runtime):
    catalog = _dictation(runtime)
    engine = catalog and catalog['engine']
    rows = [
        ('Speech to text', ENGINE_LABELS.get(engine, engine) or 'not running', _engine),
        ('Clean-up', home.preset() or 'none', _cleanup),
        ('Edit clean-ups', '', _filters),
        ('Paste with', home.input_method(), _paste),
        ('Show words while I talk', 'on' if show_words().exists() else 'off', _show_words),
        ('Sounds while I dictate', 'on' if _sounds_on() else 'off', _sounds),
        ('Copy the last dictation', 'as it was heard', _copy_last),
        ('Voice that reads aloud', _voice(), _choose_voice),
        ('Phone microphone', _phone(), None),
        ('Pair a phone', '', _pair),
    ]
    if os.access(BIN / 'gruve-canvas', os.X_OK):
        rows.append(('Open the canvas', '', _canvas))
    if number_one.is_installed():
        rows.append(('Number One', 'on' if number_one.is_on() else 'off', _number_one))
    return [*rows, ('Restart', '', _restart), ('Go back to the old system', '', _revert)]


# After these the menu has done its job. The others are settings, so it comes back with the new value.
_LEAVE = (_copy_last, _pair, _canvas)


def hub(home, runtime):
    home.ensure()
    selected = 0
    while True:
        rows = _rows(home, runtime)
        index = menu.choose('GRUVE', [f'{name:<26}{value}'.rstrip() for name, value, _ in rows], selected)
        if index is None:
            return
        selected, action = index, rows[index][2]
        if action is None:
            continue
        try:
            if action(home, runtime) or action in _LEAVE:
                return
        except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            menu.error(f'GRUVE: {error}')
