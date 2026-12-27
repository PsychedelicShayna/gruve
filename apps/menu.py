"""Rofi dialogs centered on the monitor under the pointer, not at the pointer."""
import html
import subprocess


# -3 forces context-menu placement, even when the theme requests centering.
_ROFI = ['rofi', '-monitor', '-5', '-theme-str',
         'window { location: center; anchor: center; x-offset: 0; y-offset: 0; }']


def choose(title: str, rows: list[str], selected: int = 0, message: str | None = None) -> int | None:
    if not rows:
        return None
    args = [*_ROFI, '-dmenu', '-i', '-no-custom', '-no-auto-select', '-p', title,
            '-format', 'i', '-selected-row', str(selected), '-l', str(min(12, len(rows)))]
    if message:
        args.extend(['-mesg', html.escape(message)])
    # A filename must never add a row or inject rofi's NUL-separated metadata.
    lines = [''.join(c if c.isprintable() else ' ' for c in row) for row in rows]
    result = subprocess.run(args, input='\n'.join(lines), capture_output=True, text=True)
    if result.returncode or not result.stdout.strip():
        return None
    index = int(result.stdout)
    return index if 0 <= index < len(rows) else None


def confirm_luna(stage):
    return choose('Use Luna?', ['Cancel', 'Use pipeline with Luna'], message=stage.disclosure()) == 1


def prompt(title: str, initial: str = '') -> str | None:
    result = subprocess.run([*_ROFI, '-dmenu', '-p', title, '-filter', initial, '-l', '0'],
                            input='', capture_output=True, text=True)
    return None if result.returncode else result.stdout.rstrip('\n')


def error(message: str) -> None:
    subprocess.run([*_ROFI, '-e', message])
