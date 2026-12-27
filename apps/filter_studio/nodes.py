"""Python nodes are ordinary executable presets, not a second chain format."""
import os
import signal
import subprocess
import sys
import tempfile
from pathlib import Path

from ...core.paths import python_path
from ...shape.filters import chain, library

STARTER = '''#!/usr/bin/env python3
import sys

def transform(text):
    return text

sys.stdout.write(transform(sys.stdin.read()))
'''


def _name(name):
    if (not isinstance(name, str) or not name.endswith('.py') or name.startswith('.')
            or not name.isprintable() or name.strip() != name or '/' in name or '\\' in name
            or len(name.encode()) > 220):
        raise ValueError('Use a visible Python filename without path separators')
    return name


def _scripts(home, selected, doc):
    for item in doc['files']:
        if item['name'].endswith('.py'):
            yield {'type': 'file', 'name': item['name']}
    for item in doc['presets']:
        name = item['name']
        if name.endswith('.py') and (home.presets / name).is_file() and not chain.has_manifest(home.presets / name):
            yield {'type': 'preset', 'name': name}


def _path(home, selected, doc, stage):
    if stage not in _scripts(home, selected, doc):
        raise ValueError('Choose an existing Python node')
    name = _name(stage['name'])
    if stage['type'] == 'preset':
        return library.preset_path(home, name)
    path = library.preset_path(home, selected)
    return path / name if path.is_dir() else path


def _read(path):
    with open(path, encoding='utf-8', opener=lambda p, flags: os.open(p, flags | os.O_NOFOLLOW)) as stream:
        return stream.read()


def request(home, selected, action, body):
    if action == 'try':
        return _try(body['source'], body['sample'])
    with chain.lock(home):
        doc = chain.load(home, selected)
        if action == 'list':
            return {'nodes': list(_scripts(home, selected, doc)), 'source': STARTER}
        stage = body['stage']
        if action == 'open':
            return {'source': _read(_path(home, selected, doc, stage))}
        if action != 'save':
            raise ValueError('Unknown node operation')
        changed = body['revision'] != doc['revision']
        if stage is not None and changed:
            raise ValueError('Filters changed on disk. Clone to save your edits under a new name.')
        source = body['source']
        if not source.startswith('#!') or 'python' not in source.partition('\n')[0]:
            raise ValueError('Start the script with #!/usr/bin/env python3')
        compile(source, 'node.py', 'exec')
        if stage is None:
            path = library.new_path(home, _name(body['name']))
            stage = {'type': 'preset', 'name': path.name}
        else:
            path = _path(home, selected, doc, stage)
            if _read(path) != body['original']:
                raise ValueError('The saved script changed. Clone to keep your version.')
        with tempfile.TemporaryDirectory(dir=path.parent, prefix='.node-') as folder:
            draft = Path(folder) / 'node.py'
            draft.write_text(source, encoding='utf-8')
            draft.chmod(0o700)
            if body['stage'] is None:
                library.rename(draft, path)
            else:
                os.replace(draft, path)
        return {'stage': stage, 'doc': chain.load(home, selected), 'changed': changed}


def _try(source, sample, *, isolated=False):
    with tempfile.TemporaryDirectory(prefix='gruve-sample-') as folder:
        path = Path(folder) / 'node.py'
        path.write_text(source, encoding='utf-8')
        command = [sys.executable, path]
        env = {**os.environ, 'PYTHONPATH': python_path()}
        if isolated:
            prelude = Path(__file__).resolve().parents[2] / 'shape/filters/prelude.py'
            env = {'PATH': '/usr/bin', 'LC_ALL': 'C.UTF-8'}
            command = ['bwrap', '--unshare-all', '--die-with-parent', '--ro-bind', '/usr', '/usr',
                       '--symlink', 'usr/lib', '/lib', '--symlink', 'usr/lib', '/lib64',
                       '--dev', '/dev', '--tmpfs', '/tmp', '--ro-bind', path, '/draft/node.py',
                       '--ro-bind', prelude, '/draft/gruve/shape/filters/prelude.py',
                       '--chdir', '/draft', '/usr/bin/python3', '-B', 'node.py']
        with subprocess.Popen(command, env=env, cwd=folder, start_new_session=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            try:
                out, err = child.communicate(sample.encode(), timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(child.pid, signal.SIGKILL)
                child.communicate()
                raise ValueError('Sample timed out after 10 seconds') from None
        return {'output': out.decode(errors='replace'), 'stderr': err.decode(errors='replace'), 'exit': child.returncode}
