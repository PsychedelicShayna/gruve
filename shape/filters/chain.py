"""Ordered filter manifests. Only existing local executables are addressable."""
import fcntl
import hashlib
import json
import os
import time
from contextlib import contextmanager
from pathlib import Path

from .source_files import identity, python_script
from .stages import ENTRY, Luna, Program, Transform, is_graph, legacy_stages, post_entry
from ...core.files import executable, save as save_file
from ...deliver.input_methods import DEFAULT_INPUT

_MAX_STAGES = 128
_MAX_DEPTH = 32
_FIELDS = {
    'luna': {'mode', 'repairs', 'context'},
    'file': {'name'}, 'preset': {'name'}, 'replace': {'find', 'replace'},
    'prefix': {'text'}, 'suffix': {'text'},
    'trim': set(), 'spaces': set(), 'upper': set(), 'lower': set(),
}


def manifest(path: Path) -> Path:
    return path / '.chain.json' if path.is_dir() else path.with_name(f'.{path.name}.chain.json')


def has_manifest(path):
    """Only absence permits legacy delivery; a lookup failure may hide an action."""
    try:
        manifest(path).lstat()
    except FileNotFoundError:
        return False
    return True


@contextmanager
def lock(home, *, timeout=None, follow_root=False, shared=False):
    """Serialize compare-and-replace with other editors and preset mutations."""
    # Read-only recorder snapshots support dotfile links. Editors still
    # refuse to replace content under an aliased presets root.
    folder = home.presets.resolve(strict=True) if follow_root else home.presets
    fd = os.open(folder, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    operation = fcntl.LOCK_SH if shared else fcntl.LOCK_EX
    try:
        if timeout is None:
            fcntl.flock(fd, operation)
        else:
            deadline = time.monotonic() + timeout
            while True:
                try:
                    fcntl.flock(fd, operation | fcntl.LOCK_NB)
                    break
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise ValueError('Pipelines are being edited. Try again.') from None
                    time.sleep(.01)
        yield
    finally:
        os.close(fd)


@contextmanager
def scripts_in_use(home, *, replacing=False):
    """Protect paths held by recordings, independently of the manifest editing lock.

    Readers can coexist throughout recording, transcription and delivery. The writer
    holds an exclusive lock on the profile directory for replacement, rename
    or removal, never while the user reviews the proposed changes.
    """
    fd = os.open(home.root, os.O_RDONLY | os.O_DIRECTORY)
    try:
        try:
            fcntl.flock(fd, (fcntl.LOCK_EX if replacing else fcntl.LOCK_SH) | fcntl.LOCK_NB)
        except BlockingIOError:
            if replacing:
                raise ValueError('Dictation started. Finish pending recordings before updating a script.') from None
            raise
        yield
    finally:
        os.close(fd)


def _validate(stages):
    if not isinstance(stages, list) or len(stages) > _MAX_STAGES:
        raise ValueError(f'Expected a list of at most {_MAX_STAGES} stages')
    for stage in stages:
        kind = stage.get('type') if isinstance(stage, dict) else None
        if not isinstance(kind, str) or kind not in _FIELDS or stage.keys() != _FIELDS[kind] | {'type'}:
            raise ValueError('Unknown stage or invalid stage fields')
        if kind == 'luna':
            if (stage['mode'] not in ('preview', 'apply')
                    or any(type(stage[k]) is not bool for k in ('context', 'repairs'))):
                raise ValueError('Choose Preview or Apply and explicit Luna options')
            continue
        for field in _FIELDS[kind]:
            value = stage[field]
            if not isinstance(value, str) or len(value) > 16384 or '\0' in value:
                raise ValueError(f'Invalid {field}: expected text of at most 16384 characters')
            value.encode('utf-8')  # Reject unpaired surrogates before publication.
        if kind == 'replace' and not stage['find']:
            raise ValueError('Find text cannot be empty')


def _read(path):
    sidecar = manifest(path)
    if not has_manifest(path):
        if entry := post_entry(path):
            return [{'type': 'file', 'name': entry.name}]
        return [{'type': 'file', 'name': p.name} for p in legacy_stages(path)]
    if sidecar.is_symlink() or not sidecar.is_file():
        raise ValueError(f'Expected a regular chain manifest for {path.name!r}')
    try:
        data = json.loads(sidecar.read_text(encoding='utf-8'))
    except (ValueError, RecursionError) as exc:
        raise ValueError(f'Invalid chain manifest for {path.name!r}') from exc
    if (not isinstance(data, dict) or data.keys() != {'version', 'stages'}
            or type(data['version']) is not int or data['version'] != 1):
        raise ValueError(f'Unsupported chain manifest for {path.name!r}')
    stages = data['stages']
    _validate(stages)
    if path.is_file():
        # The sole executable moves with its adjacent manifest on rename.
        for stage in stages:
            if stage['type'] == 'file':
                if stage['name'] != 'self':
                    raise ValueError('Expected self in single-file manifest')
                stage['name'] = path.name
    return stages


def luna_step(stages):
    """The Luna step that starts these stages, if there is one."""
    return stages[0] if stages and stages[0]['type'] == 'luna' else None


def _luna(step):
    return Luna(step['mode'], step['repairs'], step['context'])


def before_graph(path, entry, stages=None):
    """The Luna step in front of a graph, or nothing. A graph owns every step after that.

    Without `stages`, read what is saved. A saved list exists only to hold Luna.
    """
    saved = stages is None
    if saved:
        if not has_manifest(path):
            return ()
        stages = _read(path)
    luna = luna_step(stages)
    if stages[1 if luna else 0:] != [{'type': 'file', 'name': entry.name}] or saved and not luna:
        raise ValueError("Only Luna live editing can run before a Python post-processor. "
                         "Its other steps belong in the graph.")
    return (_luna(luna),) if luna else ()


def live_graph(path, name=ENTRY):
    """Whether the saved list is Luna and then this graph. No other list may accompany a graph.

    An earlier library has other names for the graph.
    """
    try:
        return bool(before_graph(path, path / name))
    except ValueError:
        return False


def _files(path):
    if path.is_symlink() or path.parent.is_symlink():
        raise ValueError('Cannot chain a symlinked preset')
    if executable(path):
        return {path.name: path}
    if not path.is_dir():
        raise ValueError(f'Missing or disabled filter {path.name!r}')
    # Do not follow links, even inside auxiliary folders used by the scripts.
    for directory, dirs, files in os.walk(path, onerror=_walk_error):
        if any((Path(directory) / name).is_symlink() for name in dirs + files):
            raise ValueError(f'Filter {path.name!r} contains symlinks')
    return {p.name: p for p in sorted(path.iterdir())
            if not p.name.startswith('.') and not is_graph(p) and executable(p)}


def _walk_error(error):
    raise error


def write(target, path, stages):
    """Save the steps of `path` in `target`, which can be a draft of its manifest."""
    if path.is_file():
        stages = [{'type': 'file', 'name': 'self'} if s['type'] == 'file' else s for s in stages]
    content = json.dumps({'version': 1, 'stages': stages}, ensure_ascii=False, indent=2)
    save_file(target, content + '\n')


class _Resolver:
    """Compile references once per resolution, including repeated subchains."""

    def __init__(self, home, *, definitions=None):
        self.home = home
        self.definitions = definitions
        self.compiled = {}
        self.sources = {}

    def expand(self, path, stages=None, ancestors=(), *, files=None):
        if entry := post_entry(path):
            from ...post.files import program
            if ancestors:
                raise ValueError("Use node() in a graph to call another Python post-processor.")
            before = before_graph(path, entry, stages)
            self.sources[path] = _read(path) if stages is None else stages, _files(path)
            self.compiled[path] = (*before, program(self.home.presets, entry)), 1
            return self.compiled[path]
        if path in ancestors:
            raise ValueError(f'Circular filter reference: {path.name}')
        if len(ancestors) >= _MAX_DEPTH:
            raise ValueError('Filter nesting exceeds 32 levels')
        if path in self.compiled:
            result, depth = self.compiled[path]
            if len(ancestors) + depth > _MAX_DEPTH:
                raise ValueError('Filter nesting exceeds 32 levels')
            return result, depth
        if files is None:
            files = _files(path)
        if stages is None and self.definitions is not None:
            # The library already read these under the same lock to identify
            # every caller, including parents of a broken chain.
            stages = self.definitions.get(path)
        if stages is None:
            stages = _read(path)
        _validate(stages)
        result = []
        depth = 1
        for index, stage in enumerate(stages):
            kind = stage['type']
            if kind == 'file':
                if stage['name'] not in files:
                    raise ValueError(f'Missing or disabled executable in {path.name!r}: {stage["name"]!r}')
                result.append(files[stage['name']])
            elif kind == 'preset':
                child = _target(self.home, stage['name'])
                nested, levels = self.expand(child, ancestors=(*ancestors, path))
                if nested and isinstance(nested[0], Luna):
                    raise ValueError('Luna must be enabled directly on this pipeline')
                result.extend(nested)
                depth = max(depth, levels + 1)
            elif kind == 'luna':
                if index:
                    raise ValueError('Luna can only run once, before the other filters')
                result.append(_luna(stage))
            else:
                result.append(Transform(**stage))
            if len(result) > _MAX_STAGES:
                raise ValueError(f'Expanded chain exceeds {_MAX_STAGES} stages')
            if result and result[-1].suffix == '.action' and index != len(stages) - 1:
                raise ValueError('An action must be the last stage of its filter')
        if result and isinstance(result[0], Luna) and result[-1].suffix == '.action':
            raise ValueError('Luna requires text delivery. An action cannot follow Luna')
        self.sources[path] = stages, files
        self.compiled[path] = tuple(result), depth
        return self.compiled[path]


def resolve(path):
    from .presets import Presets

    home = Presets(path.parent.parent)
    return _Resolver(home).expand(path)[0]


def _target(home, name):
    from .library import preset_path

    if not isinstance(name, str) or len(name.encode('utf-8')) > 255:
        raise ValueError('Expected a filter name')
    return preset_path(home, name)


def check_unreferenced(home, name, *, skip_malformed=False):
    # A disabled single-file filter can be re-enabled with chmod; its references persist.
    for path in home.presets.iterdir():
        other = path.name
        if (other == name or other.startswith('.') or path.is_symlink()
                or not (path.is_dir() or path.is_file()) or not has_manifest(path)):
            continue
        try:
            stages = _read(path)
        except ValueError as exc:
            # Two corrupt JSON documents must not prevent each other's
            # recovery through Studio Trash. A readable reference still wins.
            if skip_malformed and isinstance(exc.__cause__, (json.JSONDecodeError, UnicodeDecodeError)):
                continue
            raise
        if any(s['type'] == 'preset' and s['name'] == name for s in stages):
            raise ValueError(f'Filter {name!r} is used by {other!r}; remove that reference first')


def _identity(path):
    return identity(path.lstat())


def _revision(sources):
    # Include executable edits and referenced manifests, not just the visible order.
    snapshot = []
    for source, (spec, available) in sorted(sources.items()):
        sidecar = manifest(source)
        snapshot.append((source.name, source.lstat().st_ino, spec,
                         _identity(sidecar) if has_manifest(source) else None,
                         [(n, _identity(p)) for n, p in available.items()]))
    return hashlib.sha256(json.dumps(snapshot, sort_keys=True).encode()).hexdigest()


def _available(home, name, resolver):
    for other in home.preset_names():
        if other == name:
            continue
        try:
            candidate = _target(home, other)
            resolved, _ = resolver.expand(candidate)
        except (OSError, ValueError):
            continue  # A broken, unrelated filter is not an available stage.
        yield candidate, resolved


def _in_use(home, path):
    """Whether dictation runs this filter now, directly or through the active one."""
    from .library import active_path
    active = home.preset()
    if home.active_preset.is_symlink():
        direct = active_path(home)
        if direct is not None and direct.is_relative_to(path.resolve()):
            return True
    if active is None or active == path.name:
        return active is not None
    resolver = _Resolver(home)
    try:
        resolver.expand(_target(home, active))
    except (OSError, ValueError):
        return False
    return path in resolver.sources


def load(home, name):
    path = _target(home, name)
    resolver = _Resolver(home)
    resolver.expand(path)
    stages, files = resolver.sources[path]
    presets = []
    for candidate, resolved in _available(home, name, resolver):
        if resolved and isinstance(resolved[0], Program):
            continue
        if resolved and isinstance(resolved[0], Luna):
            continue
        presets.append({'name': candidate.name, 'action': bool(resolved and resolved[-1].suffix == '.action')})
        if python_script(candidate) and not has_manifest(candidate):
            presets[-1]['script'] = True
    return {'name': name, 'active': _in_use(home, path), 'input': home.input_method() or DEFAULT_INPUT,
            'revision': _revision(resolver.sources), 'stages': stages, 'presets': presets,
            'files': [{'name': n, 'action': p.suffix == '.action',
                       **({'script': True} if python_script(p) else {})} for n, p in files.items()]}


def save(home, name, revision, stages):
    _validate(stages)
    path = _target(home, name)
    with lock(home):
        current = _Resolver(home)
        before, _ = current.expand(path)
        # A newly added library preset may have become an action since review.
        available = list(_available(home, name, current))
        if _revision(current.sources) != revision:
            raise ValueError('Filters changed since opening; reload before saving')
        proposed = _Resolver(home)
        after, _ = proposed.expand(path, stages)
        # A child gaining an action or extra stages must not invalidate its callers.
        for candidate, _ in available:
            if has_manifest(candidate):
                try:
                    proposed.expand(candidate)
                except ValueError as exc:
                    raise ValueError(f'Would break filter {candidate.name!r}: {exc}') from exc
        if post_entry(path) and not luna_step(stages):
            manifest(path).unlink(missing_ok=True)
        else:
            write(manifest(path), path, stages)
        # Changing this step requires explicit consent in the native editor.
        # Saving unrelated steps must not approve a selection made elsewhere.
        if after and isinstance(after[0], Luna) and after[:1] != before[:1] and home.preset() == name:
            home.approve_luna(name, after[0])
        return load(home, name)
