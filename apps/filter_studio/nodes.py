"""Python nodes are ordinary executable presets, not a second chain format."""
import ast
import os
import selectors
import signal
import subprocess
import tempfile
import time
from contextlib import suppress
from pathlib import Path

from ...core.process import remember
from ...shape.filters import chain, gallery, library, source_files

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
        if item.get('script'):
            yield {'type': 'file', 'name': item['name']}
    for item in doc['presets']:
        name = item['name']
        if item.get('script'):
            yield {'type': 'preset', 'name': name}


def _path(home, selected, doc, stage):
    if stage not in scripts(doc):
        raise ValueError('Choose an existing Python node')
    name = stage['name']  # Already checked against the current resolved list.
    if stage['type'] == 'preset':
        return library.preset_path(home, name)
    path = library.preset_path(home, selected)
    return path / name if path.is_dir() else path


def _read(path):
    return source_files.read(path)


def _open_script(home, selected, stage):
    """Check one choice from scripts() without rebuilding the choices for all pipelines."""
    if not isinstance(stage, dict) or stage.keys() != {'type', 'name'} or not isinstance(stage['name'], str):
        raise ValueError('Choose an existing Python node')
    with chain.lock(home, shared=True):
        owner = chain._target(home, selected)
        resolver = chain._Resolver(home)
        resolver.expand(owner)
        if stage['type'] == 'file':
            path = resolver.sources[owner][1].get(stage['name'])
        elif stage['type'] == 'preset' and stage['name'] != selected:
            path = chain._target(home, stage['name'])
            # A script with its own order is a linked pipeline, just like in
            # chain.load. Open its document to edit the script it owns.
            if not path.is_file() or chain.has_manifest(path):
                raise ValueError('Choose a shared Python script')
            resolver.expand(path)
        else:
            path = None
        if path is None:
            raise ValueError('Choose an existing Python node')
        identity = chain._identity(path)
        if not source_files.python_script(path):
            raise ValueError('Choose an existing Python node')
        return source_files.read(path, expected=identity)


def request(home, selected, action, body, *, invalidated=None, recover=False):
    if action == 'try':
        return preview(body['source'], body['sample'], None)
    if action == 'open':
        return {'source': _open_script(home, selected, body['stage'])}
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
        if action != 'save':
            raise ValueError('Unknown node operation')
        changed = doc is None or body['revision'] != doc['revision']
        if stage is not None and changed:
            raise ValueError('Filters changed on disk. Clone to save your edits under a new name.')
        source = body['source']
        source_files.check_python('node.py', source)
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


def _sample_io(child, sample, cancelled, trial_deadline):
    """Drain both pipes while writing so neither a noisy child nor a large sample can block Stop."""
    deadline = time.monotonic() + 10
    if trial_deadline is not None:
        deadline = min(deadline, trial_deadline)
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
                raise ValueError('This trial took too long' if deadline == trial_deadline
                                 else 'Sample timed out after 10 seconds')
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


def network_imports(source):
    """A hint for offline trials. The sandbox still isolates every other script."""
    modules = {'urllib.request', 'http.client', 'socket', 'requests', 'httpx', 'aiohttp', 'openai', 'anthropic',
               # What a GRUVE node needs to send a request. A node that only edits text imports none of them.
               *('gruve.post.' + name for name in ('endpoints', 'judges', 'Request', 'MessagesEndpoint', 'ResponsesEndpoint',
                                                   'CompletionsEndpoint', 'DecisionEndpoint'))}
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError, RecursionError, MemoryError):
        return False
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            imports = [alias.name for alias in node.names]
        elif isinstance(node, ast.ImportFrom) and node.module and not node.level:
            imports = [node.module, *(node.module + '.' + alias.name for alias in node.names)]
        else:
            continue
        if modules.intersection(imports):
            return True
    return False


def preview(source, sample, cancelled, *, filename='node.py', companions=None, deadline=None):
    """Native and web Studio use the same isolated sample runner."""
    if info := source_files.model_info(source):
        return dict(output=sample, stderr=f"Needs {info['provider']}, skipped offline", exit=0, skipped=True)
    if network_imports(source):
        return dict(output=sample, stderr='Imports networking code, skipped offline', exit=0, skipped=True)
    # runpy needs no shebang. Omit only the generated comment lines so source
    # locations in the traceback match the function editor's line numbers.
    body = function_body(source)
    if body is not None:
        source = body + _TAIL
    return _try(source, sample, filename=filename, companions=companions, cancelled=cancelled, deadline=deadline)


def _try(source, sample, *, filename='node.py', companions=None, cancelled=None, deadline=None):
    gallery._validate_filename(filename, limit=255)
    if filename == 'gruve' or filename.endswith('.action'):
        raise ValueError('Choose a text step to try')
    if not isinstance(source, str) or len(source.encode()) > source_files.MAX_SOURCE:
        raise ValueError('Scripts must fit in 256 KiB')
    if not isinstance(sample, str) or len(sample.encode()) > 1024 * 1024:
        raise ValueError('Samples must fit in 1 MiB')
    if companions is None:
        companions = {}
    if not isinstance(companions, dict) or len(companions) > 32:
        raise ValueError('Try supports up to 32 companion files')
    total = 0
    for name, content in companions.items():
        gallery._validate_filename(name, limit=255)
        if (name == filename or not name.endswith(('.md', '.txt'))
                or not isinstance(content, str) or '\0' in content):
            raise ValueError('Use only plain text companion files')
        total += len(content.encode())
        if total > 1024 * 1024:
            raise ValueError('Companion files must fit in 1 MiB together')

    with tempfile.TemporaryDirectory(prefix='gruve-sample-') as folder:
        # Only this step, its text fixtures and the shared helper are visible.
        # No fallback to running the script in the desktop session.
        prelude = Path(__file__).resolve().parents[2] / 'shape/filters/prelude.py'
        env = {'PATH': '/usr/bin', 'LC_ALL': 'C.UTF-8'}
        command = ['bwrap', '--unshare-all', '--die-with-parent', '--ro-bind', '/usr', '/usr',
                   '--symlink', 'usr/lib', '/lib', '--symlink', 'usr/lib', '/lib64',
                   '--dev', '/dev', '--size', str(8 << 20), '--tmpfs', '/tmp',
                   '--ro-bind', prelude, '/draft/gruve/shape/filters/prelude.py']
        for name, content in {filename: source, **companions}.items():
            path = Path(folder) / name
            path.write_text(content, encoding='utf-8')
            command.extend(['--ro-bind', path, '/draft/' + name])
        command.extend(['--remount-ro', '/dev', '--remount-ro', '/',
                        '--chdir', '/draft', '/usr/bin/python3', '-B', '-c',
                        'import resource, runpy, sys; '
                        'resource.setrlimit(resource.RLIMIT_AS, (512 << 20,) * 2); '
                        'resource.setrlimit(resource.RLIMIT_FSIZE, (1 << 20,) * 2); '
                        'resource.setrlimit(resource.RLIMIT_NPROC, (16,) * 2); '
                        'sys.argv.pop(0); runpy.run_path(sys.argv[0], run_name="__main__")',
                        '/draft/' + filename])
        with subprocess.Popen(command, env=env, cwd=folder, start_new_session=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            remember(child)
            try:
                out, err = _sample_io(child, sample, cancelled, deadline)
            finally:
                if child.returncode is None:
                    with suppress(ProcessLookupError):
                        child.started.send_group(signal.SIGKILL)
        try:
            output = out.decode()
        except UnicodeDecodeError:
            raise ValueError('The script returned invalid UTF-8 text') from None
        return {'output': output, 'stderr': err.decode(errors='replace'), 'exit': child.returncode}
