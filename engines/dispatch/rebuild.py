#!/usr/bin/env python3
"""Rebuild native executables from included source using audited local caches only."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess

root = Path(__file__).resolve().parent
for tool in ['go', 'cargo', 'cc', 'pkg-config']:
    if not shutil.which(tool): raise SystemExit('Missing build dependency: ' + tool)
subprocess.run(['pkg-config', '--exists', 'mpv'], check=True)
subprocess.run(['go', 'build', '-mod=readonly', '-o', str(root / 'bin/bnuuy-tts'), './cmd/bnuuy-tts'], cwd=root / 'source/bnuuy-tts', env={**os.environ, 'GOPROXY': 'off', 'GOSUMDB': 'off'}, check=True)
subprocess.run(['cargo', 'build', '--offline', '--locked', '--release', '-p', 'koko'], cwd=root / 'source/Kokoros', env={**os.environ, 'CARGO_NET_OFFLINE': 'true'}, check=True)
shutil.copy2(root / 'source/Kokoros/target/release/koko', root / 'bin/koko')
manifest = json.loads((root / 'MANIFEST.json').read_text())
manifest['machine'] = platform.machine()
manifest['platform'] = platform.platform()
manifest['rebuilt_locally'] = True
for name in ['koko', 'bnuuy-tts']:
    binary = root / 'bin' / name
    with binary.open('rb') as stream: manifest['sha256']['bin/' + name] = hashlib.file_digest(stream, 'sha256').hexdigest()
    manifest['ldd'][name] = subprocess.check_output(['ldd', str(binary)], text=True)
(root / 'MANIFEST.json').write_text(json.dumps(manifest, indent=2) + '\n')
print('Rebuilt using local caches; run install.py. No dependencies were downloaded.')
