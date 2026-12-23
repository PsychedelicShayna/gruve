#!/usr/bin/env python3
"""Install the voice picker from this checkout without starting services."""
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
config = Path(os.environ.get('XDG_CONFIG_HOME') or home / '.config') if home == Path.home().resolve() else home / '.config'
backup = home / '.local/state/bnuuy-voice/install-backups' / str(time.time_ns())

def save(path, *, write_through=False):
    if path.exists() or path.is_symlink():
        destination = backup / str(path).lstrip('/')
        destination.parent.mkdir(parents=True, exist_ok=True)
        if write_through and path.is_symlink():
            shutil.copy2(path, destination.with_name(destination.name + '.symlink'), follow_symlinks=False)
        shutil.copy2(path, destination, follow_symlinks=write_through)

launcher = home / '.local/bin/gruve'
save(launcher)
launcher.parent.mkdir(parents=True, exist_ok=True)
launcher.unlink(missing_ok=True)
launcher.symlink_to(root.parents[1] / 'service/bin/gruve')
unit = config / 'systemd/user/gruve-speak.service'
save(unit)
unit.parent.mkdir(parents=True, exist_ok=True)
if unit.is_symlink(): unit.unlink()
shutil.copy2(root / 'integration/gruve-speak.service', unit)
if a.hotkeys:
    target = config / 'i3/config'
    if target.exists():
        text = target.read_text()
        lines = text.splitlines()
        bindings = {'Control+Menu': 'gruve speak toggle', '$mod+Menu': 'gruve speak select'}
        for key, command in bindings.items():
            executable, argument = command.split(maxsplit=1)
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
print(f'Installed the voice picker from {root}; backups: {backup}')
print('No activation. Explicitly daemon-reload, enable/start gruve-speak.service, then reload i3 when ready.')
