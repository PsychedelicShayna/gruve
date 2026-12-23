"""Rofi cards for local voice startup parameters; edits remain pending until Select."""
import html
import math
import shutil
import subprocess
import sys


PARAMETERS = {
    'speed': ('Speed', 0.5, 2.0, ('0.70', '0.80', '0.85', '0.90', '0.95', '1.00', '1.10', '1.20')),
    'initial_silence': ('Initial silence (tokens)', 0, 100, ('0', '5', '10', '20', '50')),
}


def validate_parameter(key, value):
    if key not in PARAMETERS:
        raise ValueError('Unknown voice parameter: ' + key)
    label, minimum, maximum, _ = PARAMETERS[key]
    text = str(value).strip()
    try:
        number = int(text) if key == 'initial_silence' else float(text)
    except (ValueError, TypeError):
        raise ValueError(f'{label} must be a number from {minimum} to {maximum}') from None
    if not minimum <= number <= maximum or not math.isfinite(number):
        raise ValueError(f'{label} must be from {minimum} to {maximum}')
    return number


def validate_tweaks(tweaks):
    if not isinstance(tweaks, dict):
        raise ValueError('Voice tweaks must be an object')
    return {key: validate_parameter(key, value) for key, value in tweaks.items()}


def format_value(value):
    return f'{value:g}'


def notify_invalid(error):
    if shutil.which('notify-send'):
        subprocess.run(['notify-send', 'Invalid voice parameter', str(error)], check=False)
    else:
        print(str(error), file=sys.stderr)


def rofi(rows, *options, custom=False):
    command = ['rofi', '-dmenu', '-i', '-no-sort']
    if not custom:
        command.extend(['-no-custom', '-format', 'i'])
    command.extend(options)
    result = subprocess.run(command, input='\n'.join(rows) + '\n', text=True, capture_output=True)
    if result.returncode == 1:
        return None
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Rofi failed')
    return result.stdout.strip()


def edit_parameter(key, current):
    label, _, _, presets = PARAMETERS[key]
    rows = list(dict.fromkeys([format_value(current), *presets]))
    entered = rofi(rows, '-p', label, '-selected-row', '0', custom=True)
    if entered is None:
        return None
    return validate_parameter(key, entered)


def choose_local_voice(voice, stored_tweaks):
    """Return accepted overrides, or None on Esc without side effects."""
    pending = validate_tweaks(stored_tweaks)
    defaults = voice['defaults']
    title = html.escape(voice['id'].removeprefix('local:'))
    language = html.escape(voice['language_name'])
    while True:
        rows = ['Select']
        actions = [None]
        details = []
        for key, (label, _, _, _) in PARAMETERS.items():
            default = defaults[key]
            current = pending.get(key, default)
            origin = 'tweak' if key in pending else 'config/default'
            row = f'{label}: {format_value(current)}'
            if current != default:
                row += f' (default {format_value(default)})'
            rows.append(row)
            actions.append(('edit', key))
            details.append(html.escape(f'{label}: {format_value(current)} [{origin}]'))
            if key in pending:
                rows.append('Reset ' + label)
                actions.append(('reset', key))
        message = f'<big><b>{title} · {language}</b></big>\n' + '\n'.join(details)
        selected = rofi(rows, '-p', 'Local voice', '-selected-row', '0', '-mesg', message,
                        '-theme-str', 'window { width: 60%; }')
        if selected is None:
            return None
        index = int(selected)
        if not 0 <= index < len(actions):
            raise ValueError('Invalid voice card selection')
        if index == 0:
            return pending
        action, key = actions[index]
        if action == 'reset':
            pending.pop(key, None)
            continue
        try:
            value = edit_parameter(key, pending.get(key, defaults[key]))
            if value is not None:
                pending[key] = value
        except ValueError as error:
            notify_invalid(error)
