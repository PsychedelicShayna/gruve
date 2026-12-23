#!/usr/bin/env python3
"""Install the stable source checkout dispatcher without starting services."""
import argparse
import os
from pathlib import Path
import re
import shutil
import shlex
import time

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--home', type=Path, default=Path.home())
p.add_argument('--hotkeys', action='store_true', help='Update existing i3 config with voice bindings')
a = p.parse_args()
root = Path(__file__).resolve().parent
home = a.home.resolve()
config = Path(os.environ.get('XDG_CONFIG_HOME', home / '.config')) if home == Path.home().resolve() else home / '.config'
backup = home / '.local/state/bnuuy-voice/install-backups' / str(time.time_ns())

def save(path, *, write_through=False):
    if path.exists() or path.is_symlink():
        destination = backup / str(path).lstrip('/')
        destination.parent.mkdir(parents=True, exist_ok=True)
        if write_through and path.is_symlink():
            shutil.copy2(path, destination.with_name(destination.name + '.symlink'), follow_symlinks=False)
        shutil.copy2(path, destination, follow_symlinks=write_through)

launcher = home / '.local/bin/bnuuy-voice'
save(launcher)
launcher.parent.mkdir(parents=True, exist_ok=True)
launcher.unlink(missing_ok=True)
launcher.symlink_to(root / 'bin/bnuuy-voice')
unit = config / 'systemd/user/bnuuy-voice.service'
save(unit)
unit.parent.mkdir(parents=True, exist_ok=True)
if unit.is_symlink(): unit.unlink()
shutil.copy2(root / 'integration/bnuuy-voice.service', unit)
if a.hotkeys:
    target = config / 'i3/config'
    if target.exists():
        text = target.read_text()
        lines = text.splitlines()
        bindings = {'Control+Menu': 'bnuuy-voice toggle', '$mod+Menu': 'bnuuy-voice select'}
        for key, command in bindings.items():
            executable, argument = command.split()
            binding = f'bindsym {key} exec --no-startup-id {shlex.quote(str(home / ".local/bin" / executable))} {argument}'
            pattern = re.compile(r'^\s*bindsym\s+' + re.escape(key) + r'\s+')
            found = False
            updated = []
            for line in lines:
                if pattern.search(line):
                    if not found: updated.append(binding)
                    found = True
                else: updated.append(line)
            if not found: updated.append(binding)
            lines = updated
        changed = '\n'.join(lines) + '\n'
        if changed != text:
            save(target, write_through=True)
            target.write_text(changed)
print(f'Installed dispatcher from {root}; backups: {backup}')
print('No activation. Explicitly daemon-reload, enable/start bnuuy-voice.service, then reload i3 when ready.')
