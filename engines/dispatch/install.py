#!/usr/bin/env python3
"""Install to the selected HOME without activation, downloads, or overwrites."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tomllib


def toml_tables(value, prefix=()):
    lines = []
    if prefix:
        lines.append('[' + '.'.join(json.dumps(key) for key in prefix) + ']')
    for key, item in value.items():
        if not isinstance(item, dict):
            lines.append(json.dumps(key) + ' = ' + json.dumps(item, ensure_ascii=False))
    for key, item in value.items():
        if isinstance(item, dict):
            lines.extend(['', *toml_tables(item, (*prefix, key))])
    return lines

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--home', type=Path, default=Path.home())
a = p.parse_args()
root = Path(__file__).resolve().parent
manifest = json.loads((root / 'MANIFEST.json').read_text())
if sys.version_info < (3, 11): p.error('Python 3.11 or later required')
if platform.system() != 'Linux' or platform.machine() != manifest['machine']:
    p.error('Native binaries require Linux ' + manifest['machine'] + '; use rebuild.py on target')
for relative, expected in manifest['sha256'].items():
    with (root / relative).open('rb') as stream:
        if hashlib.file_digest(stream, 'sha256').hexdigest() != expected:
            p.error('Checksum mismatch: ' + relative)
for name in ['koko', 'bnuuy-tts']:
    binary = root / 'bin' / name
    binary.chmod(0o755)  # Python zipfile extraction does not preserve executable bits.
    result = subprocess.run(['ldd', str(binary)], capture_output=True, text=True)
    if result.returncode or 'not found' in result.stdout:
        p.error(name + ' requires compatible native libraries:\n' + result.stdout + result.stderr)
    subprocess.run([str(binary), '--help'], stdout=subprocess.DEVNULL, check=True)
home = a.home.expanduser().resolve()
config = Path(os.environ.get('XDG_CONFIG_HOME', home / '.config')) if home == Path.home().resolve() else home / '.config'
data = Path(os.environ.get('XDG_DATA_HOME', home / '.local/share')) if home == Path.home().resolve() else home / '.local/share'
destination = data / 'bnuuy-voice'
outputs = [destination, home / '.local/bin/bnuuy-tts', home / '.local/bin/bnuuy-stt', home / '.local/bin/kokoswap', config / 'bnuuy-tts', config / 'bnuuy-stt', config / 'systemd/user/bnuuy-tts.service', config / 'systemd/user/bnuuy-stt.service']
outputs.append(home / '.local/bin/bnuuy-tts-wayland')
outputs.extend([home / '.local/bin/bnuuy-voice', config / 'systemd/user/bnuuy-voice.service'])
for path in outputs:
    if path.exists() or path.is_symlink(): p.error('Refusing to overwrite ' + str(path))
shutil.copytree(root, destination)
for name in ['koko', 'bnuuy-tts']:
    (destination / 'bin' / name).chmod(0o755)
launchers = {'bnuuy-tts': destination / 'bin/bnuuy-tts', 'bnuuy-stt': destination / 'source/bnuuy-stt/bin/bnuuy-stt', 'kokoswap': destination / 'source/bnuuy-tts/scripts/kokoswap'}
launchers['bnuuy-tts-wayland'] = destination / 'source/bnuuy-tts/scripts/bnuuy-tts-wayland'
launchers['bnuuy-voice'] = destination / 'bin/bnuuy-voice'
for name, source in launchers.items():
    source.chmod(0o755)
    target = home / '.local/bin' / name
    target.parent.mkdir(parents=True, exist_ok=True)
    target.symlink_to(source)
for project in ['bnuuy-stt', 'bnuuy-tts']:
    target = config / project / 'config.toml'
    target.parent.mkdir(parents=True, exist_ok=True)
    text = (destination / 'source' / project / 'config.example.toml').read_text()
    if project == 'bnuuy-tts':
        settings = tomllib.loads(text)
        settings['daemon'].pop('runtime_dir', None)
        settings['daemon'].pop('socket_dir', None)
        settings['kokoro'].update(binary=str(destination / 'bin/koko'), root=str(destination / 'assets/kokoro'), model=str(destination / 'assets/kokoro/checkpoints/kokoro-v1.0.onnx'), data=str(destination / 'assets/kokoro/data/voices-v1.0.bin'))
        text = '\n'.join(toml_tables(settings)) + '\n'
    target.write_text(text)
    unit = destination / ('source/bnuuy-stt/integration/bnuuy-stt.service' if project == 'bnuuy-stt' else 'source/bnuuy-tts/systemd/user/bnuuy-tts.service')
    service = config / 'systemd/user' / (project + '.service')
    service.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(unit, service)
shutil.copy2(destination / 'integration/bnuuy-voice.service', config / 'systemd/user/bnuuy-voice.service')
completion = config / 'fish/completions/bnuuy-tts.fish'
completion.parent.mkdir(parents=True, exist_ok=True)
if not completion.exists(): shutil.copy2(destination / 'source/bnuuy-tts/completions/bnuuy-tts.fish', completion)
print('Installed:', destination)
print('Nothing activated. Add ~/.local/bin to PATH. See README.md for enrollment, audio, optional desktop adapters, and service activation.')
