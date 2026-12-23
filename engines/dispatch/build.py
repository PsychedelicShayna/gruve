#!/usr/bin/env python3
"""Build a credential-free Linux native voice ZIP from explicit local inputs."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import zipfile

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--tts', type=Path, required=True)
p.add_argument('--stt', type=Path, required=True)
p.add_argument('--kokoros', type=Path, required=True)
p.add_argument('--koko', type=Path, required=True)
p.add_argument('--output', type=Path, required=True)
a = p.parse_args()
root = Path(__file__).resolve().parent

def tracked(source, destination, allowed):
    names = subprocess.check_output(['git', '-C', str(source), 'ls-files', '--cached', '--others', '--exclude-standard', '-z']).decode().split('\0')
    for name in names:
        path = source / name
        if name and path.is_file() and not path.is_symlink() and allowed(Path(name)):
            target = destination / name
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, target)

def revision(path):
    return subprocess.check_output(['git', '-C', str(path), 'rev-parse', 'HEAD'], text=True).strip()

with tempfile.TemporaryDirectory(prefix='bnuuy-voice-build-') as tmp:
    stage = Path(tmp) / 'bnuuy-voice'
    stage.mkdir()
    for name in ['install.py', 'install-source.py', 'rebuild.py', 'README.md']:
        shutil.copy2(root / name, stage / name)
    tracked(a.tts, stage / 'source/bnuuy-tts', lambda n: (n.parts[0] == 'cmd' and n.suffix == '.go') or str(n) in {'scripts/kokoswap', 'scripts/bnuuy-tts-wayland', 'scripts/migrate-install.py', 'completions/bnuuy-tts.fish', 'systemd/user/bnuuy-tts.service', 'docs/kokoro-voices.md', 'go.mod', 'go.sum', 'Makefile', 'README.md', 'config.example.toml'})
    tracked(a.stt, stage / 'source/bnuuy-stt', lambda n: (n.parts[0] == 'bnuuy_stt' and (n.suffix == '.py' or n.parts[1:2] == ('examples',))) or (n.parts[0] == 'integration' and n.suffix in {'.conf', '.service'}) or str(n) in {'bin/bnuuy-stt', 'README.md', 'config.example.toml', 'integration/CUTOVER.md'})
    tracked(a.kokoros, stage / 'source/Kokoros', lambda n: (n.parts[0] in {'koko', 'kokoros', 'kokoros-openai'} and n.suffix in {'.rs', '.toml'}) or str(n) in {'Cargo.toml', 'Cargo.lock', 'README.md'} or n.name.startswith(('LICENSE', 'COPYING', 'NOTICE')))
    (stage / 'bin').mkdir()
    shutil.copy2(root / 'bin/bnuuy-voice', stage / 'bin/bnuuy-voice')
    (stage / 'bnuuy_voice').mkdir()
    for file in (root / 'bnuuy_voice').glob('*.py'):
        shutil.copy2(file, stage / 'bnuuy_voice' / file.name)
    shutil.copytree(root / 'integration', stage / 'integration')
    subprocess.run(['go', 'build', '-mod=readonly', '-o', str(stage / 'bin/bnuuy-tts'), './cmd/bnuuy-tts'], cwd=stage / 'source/bnuuy-tts', env={**__import__('os').environ, 'GOPROXY': 'off', 'GOSUMDB': 'off'}, check=True)
    shutil.copy2(a.koko, stage / 'bin/koko')
    # The only large inputs are the documented public Kokoro v1.0 artifacts.
    for name in ['checkpoints/kokoro-v1.0.onnx', 'data/voices-v1.0.bin']:
        target = stage / 'assets/kokoro' / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(a.tts / 'models/kokoro' / name, target)
    (stage / 'licenses').mkdir()
    for file in (root / 'licenses').iterdir():
        shutil.copy2(file, stage / 'licenses' / file.name)
    manifest = {'platform': platform.platform(), 'machine': platform.machine(), 'sources': {str(s.name): revision(s) for s in [a.tts, a.stt, a.kokoros]}, 'koko_origin': str(a.koko.resolve()), 'model_origin': 'https://github.com/thewh1teagle/kokoro-onnx/releases/tag/model-files-v1.0', 'sha256': {}, 'ldd': {}}
    manifest['source_worktrees_dirty'] = {s.name: bool(subprocess.check_output(['git', '-C', str(s), 'status', '--porcelain'])) for s in [a.tts, a.stt, a.kokoros]}
    manifest['source_binary_match'] = 'TTS built from bundled working source; existing koko binary build provenance is not independently attested by the accompanying Kokoros checkout.'
    for binary in [stage / 'bin/bnuuy-tts', stage / 'bin/koko']:
        manifest['ldd'][binary.name] = subprocess.check_output(['ldd', str(binary)], text=True)
    for file in sorted(stage.rglob('*')):
        if file.is_file():
            with file.open('rb') as stream:
                manifest['sha256'][str(file.relative_to(stage))] = hashlib.file_digest(stream, 'sha256').hexdigest()
    (stage / 'MANIFEST.json').write_text(json.dumps(manifest, indent=2) + '\n')
    a.output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(a.output, 'w', compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
        for file in sorted(stage.rglob('*')):
            if file.is_file(): archive.write(file, str(file.relative_to(stage.parent)))
    print(f'{a.output}: {a.output.stat().st_size} bytes')
