"""Python nodes are ordinary executable presets, not a second chain format."""
import ast
import os
import selectors
import signal
import subprocess
import sys
import tempfile
import time
from contextlib import suppress
from pathlib import Path

from ...core.paths import python_path
from ...core.process import remember
from ...shape.filters import chain, library

FUNCTION = 'def transform(text: str) -> str:\n    return text\n'
_HEAD = '#!/usr/bin/env python3\n# GRUVE text filter\n'
_TAIL = '''

if __name__ == "__main__":
    import sys
    sys.stdout.write(transform(sys.stdin.read()))
'''
STARTER = _HEAD + FUNCTION + _TAIL


def function_body(source):
    """Recognize only the exact adapter. Hand-written scripts stay whole."""
    if source.startswith(_HEAD) and source.endswith(_TAIL):
        return source[len(_HEAD):-len(_TAIL)]
    return None


def executable(body):
    """Check the one-input entry point without importing or evaluating the filter."""
    tree = ast.parse(body, 'filter.py')
    found = [node for node in tree.body
             if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name == 'transform']
    if len(found) == 1 and isinstance(found[0], ast.FunctionDef):
        args = found[0].args
        if (len(args.posonlyargs + args.args) == 1 and not args.kwonlyargs
                and args.vararg is None and args.kwarg is None):
            return _HEAD + body + _TAIL
    raise ValueError('Define one function that accepts the text and returns a string, e.g. def transform(text: str) -> str:')


def _name(name):
    if (not isinstance(name, str) or not name.endswith('.py') or name.startswith('.')
            or not name.isprintable() or name.strip() != name or '/' in name or '\\' in name
            or len(name.encode()) > 220):
        raise ValueError('Use a visible Python filename without path separators')
    return name


def scripts(doc):
    for item in doc['files']:
        if item['name'].endswith('.py'):
            yield {'type': 'file', 'name': item['name']}
    for item in doc['presets']:
        name = item['name']
        if item.get('script'):
            yield {'type': 'preset', 'name': name}


def _path(home, selected, doc, stage):
    if stage not in scripts(doc):
        raise ValueError('Choose an existing Python node')
    name = _name(stage['name'])
    if stage['type'] == 'preset':
        return library.preset_path(home, name)
    path = library.preset_path(home, selected)
    return path / name if path.is_dir() else path


def _read(path):
    with open(path, encoding='utf-8', opener=lambda p, flags: os.open(p, flags | os.O_NOFOLLOW)) as stream:
        return stream.read()


def request(home, selected, action, body, *, invalidated=None, recover=False):
    if action == 'try':
        return _try(body['source'], body['sample'])
    with chain.lock(home):
        try:
            doc = chain.load(home, selected)
        except (OSError, ValueError):
            if not (recover and action == 'save' and body['stage'] is None):
                raise
            doc = None
        if action == 'list':
            return {'nodes': list(scripts(doc)), 'source': STARTER}
        stage = body['stage']
        if action == 'open':
            return {'source': _read(_path(home, selected, doc, stage))}
        if action != 'save':
            raise ValueError('Unknown node operation')
        changed = doc is None or body['revision'] != doc['revision']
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
                with chain.scripts_in_use(home, replacing=True):
                    if invalidated is not None and invalidated.is_set():
                        raise ValueError('Recording state changed. Review the script and save again when idle.')
                    os.replace(draft, path)
        try:
            latest = chain.load(home, selected) if doc is not None else None
        except (OSError, ValueError):
            if not recover:
                raise
            latest, changed = None, True
        return {'stage': stage, 'doc': latest, 'changed': changed}


def _sample_io(child, sample, cancelled):
    """Drain both pipes while writing so neither a noisy child nor a large sample can block Stop."""
    deadline = time.monotonic() + 10
    pending = memoryview(sample.encode())
    out, err = bytearray(), bytearray()
    with selectors.DefaultSelector() as pipes:
        for stream in (child.stdin, child.stdout, child.stderr):
            os.set_blocking(stream.fileno(), False)
        pipes.register(child.stdin, selectors.EVENT_WRITE)
        pipes.register(child.stdout, selectors.EVENT_READ, out)
        pipes.register(child.stderr, selectors.EVENT_READ, err)
        while pipes.get_map() or child.poll() is None:
            if cancelled is not None and cancelled.is_set():
                raise ValueError('Sample stopped')
            if time.monotonic() >= deadline:
                raise ValueError('Sample timed out after 10 seconds')
            for key, _ in pipes.select(0.05):
                if key.fileobj is child.stdin:
                    try:
                        pending = pending[os.write(key.fd, pending[:65536]):]
                        if pending:
                            continue
                    except BrokenPipeError:
                        pass
                else:
                    chunk = os.read(key.fd, 65536)
                    if chunk:
                        key.data.extend(chunk)
                        if len(out) + len(err) > 1024 * 1024:
                            raise ValueError('Sample output exceeded 1 MiB')
                        continue
                pipes.unregister(key.fileobj)
                key.fileobj.close()
    return out, err


def preview(source, sample, cancelled):
    """The desktop editor only offers the isolated sample runner."""
    # runpy needs no shebang. Omit only the generated comment lines so source
    # locations in the traceback match the function editor's line numbers.
    body = function_body(source)
    if body is not None:
        source = body + _TAIL
    return _try(source, sample, isolated=True, cancelled=cancelled)


def _try(source, sample, *, isolated=False, cancelled=None):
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
                       '--chdir', '/draft', '/usr/bin/python3', '-B', '-c',
                       'import resource, runpy; resource.setrlimit(resource.RLIMIT_AS, (512 << 20,) * 2); '
                       'runpy.run_path("node.py", run_name="__main__")']
        with subprocess.Popen(command, env=env, cwd=folder, start_new_session=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            remember(child)
            try:
                out, err = _sample_io(child, sample, cancelled)
            finally:
                if child.returncode is None:
                    with suppress(ProcessLookupError):
                        child.started.send_group(signal.SIGKILL)
        return {'output': out.decode(errors='replace'), 'stderr': err.decode(errors='replace'), 'exit': child.returncode}
