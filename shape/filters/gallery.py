"""Studio's view of real folders, shared files and the links between them.

Each folder is its own document. Links refer to other documents, not copies.
A full library scan resolves each dependency once, even in a diamond graph.
"""
import hashlib
import json
import os
import shutil
import stat
from contextlib import contextmanager, ExitStack, nullcontext, suppress
from pathlib import Path
from tempfile import TemporaryDirectory, mkdtemp

from . import chain, library, source_files
from .stages import Luna
from ...core import files
from ...core.files import executable
from ...deliver.input_methods import DEFAULT_INPUT


class Changed(ValueError):
    """The reviewed version is no longer current."""


class Busy(ValueError):
    """A recording still holds a file."""


class NativeOnly(ValueError):
    """A launch or an authorization requires the native controls."""


def _companion(path):
    return source_files.companion(path) if path.is_file() else None


def _paths(path):
    if path.is_dir():
        return sorted((p for p in path.iterdir() if not p.name.startswith('.')), key=lambda p: p.name)
    prompt = _companion(path)
    return [path, prompt] if prompt else [path]


def _entries(path):
    for item in _paths(path):
        if item.is_symlink() or item.name == '__pycache__' and item.is_dir():
            continue
        prompt = ((item != path if path.is_file() else item.name == 'system-prompt.md')
                  and item.is_file() and not executable(item))
        entry = source_files.entry(item, prompt=prompt)
        if entry['kind'] == 'python' and entry['editable']:
            try:
                source = source_files.read(item)
                entry['model'] = source_files.model_info(source)
                if entry['model']:
                    expected = (item.with_suffix('.md') if source_files.paired_prompt(source)
                                else item.with_name('system-prompt.md'))
                    entry['prompt'] = expected.name
                    if expected.is_symlink() or not expected.is_file() or executable(expected):
                        entry['problem'] = f'Missing or invalid prompt · {expected.name}'
            except (OSError, ValueError, RecursionError):
                entry['editable'] = False
        if item.is_dir():
            entry['kind'] = 'folder'
        yield entry


def _revision(path):
    """Review editable files and execution inputs. Ignore logs and runtime caches."""
    if path.is_dir():
        info = path.lstat()
        snapshot = [(path.name, (info.st_dev, info.st_ino, info.st_mode))]
        paths = sorted(p for p in path.iterdir() if p.name in ('.chain.json', 'system-prompt.md')
                       or not p.name.startswith('.') and (p.is_symlink() or executable(p)))
    else:
        snapshot = []
        paths = _paths(path)
        if chain.has_manifest(path):
            paths.append(chain.manifest(path))
        # Remember name collisions even when a script's prompt is absent.
        neighbor = path.with_suffix('.md')
        if os.path.lexists(neighbor) and neighbor not in paths:
            paths.append(neighbor)
    snapshot.extend((p.name, chain._identity(p)) for p in paths)
    return hashlib.sha256(repr(snapshot).encode()).hexdigest()


def _reachable(name, graph):
    seen, pending = set(), [name]
    while pending:
        here = pending.pop()
        if here not in seen:
            seen.add(here)
            pending.extend(graph.get(here, ()))
    return seen


def _link(name, resolved, script=False):
    result = dict(name=name, action=bool(resolved and resolved[-1].suffix == '.action'))
    if script:
        result['script'] = True
    return result


def _problem(step, local, rows):
    if step['type'] == 'file':
        if step['name'] not in local:
            return f"Missing or disabled file · {step['name']}"
        return local[step['name']].get('problem', '')
    if step['type'] == 'preset':
        child = rows.get(step['name'])
        if not child:
            return f"Missing pipeline · {step['name']}"
        if child['editing'] != 'off':
            return 'Luna must be on the main pipeline'
        return child['error']
    return ''


class Library:
    def __init__(self, home):
        self.home = home
        self.rows, self.graph, self.paths, self.versions = {}, {}, {}, {}
        self.resolver = chain._Resolver(home)
        self.active = home.preset()
        for name in home.preset_names():
            self.rows[name] = self._scan(name)
        self.callers = {}
        for caller, deps in self.graph.items():
            for child in set(deps):
                self.callers.setdefault(child, []).append(caller)
        direct = library.active_path(home) if home.active_preset.is_symlink() else None
        owner = self.active
        if direct and direct.is_relative_to(root := home.presets.resolve()) and direct != root:
            owner = direct.relative_to(root).parts[0]
        self.selection = (self.active, chain._identity(home.active_preset)) if direct else self.active
        current = _reachable(owner, self.graph)
        for name, row in self.rows.items():
            row['active'] = name in current
            row['selected'] = name == self.active
            row['used_by'] = self.callers.get(name, [])
            row['callers'] = sorted(_reachable(name, self.callers) - {name})
            row['revision'] = self.stamp(name)
            local = {p['name']: p for p in row['files'] if p['kind'] in ('python', 'action', 'executable')}
            row['problems'] = [_problem(s, local, self.rows) for s in row['stages']]

    def _scan(self, name):
        row = dict(name=name, kind='pipeline', folder=False, files=[], stages=[], error='',
                   action=False, editing='off', needs_approval=False, legacy=False,
                   repairable=False, models=[])
        try:
            path = library.preset_path(self.home, name, allow_links=True)
            row['folder'] = path.is_dir()
            if row['folder'] and any(p.is_symlink() for p in path.iterdir()):
                raise ValueError(f'Pipeline {name!r} contains symlinks. Remove the links before editing.')
            self.paths[name] = path
            row['legacy'] = not chain.has_manifest(path)
            row['kind'] = source_files.kind(path) if row['legacy'] else 'pipeline'
            row['files'] = list(_entries(path))
            row['models'] = [item['model'] for item in row['files'] if item.get('model')]
            self.versions[name] = _revision(path)
            stages = row['stages'] = chain._read(path)
            self.graph[name] = [s['name'] for s in stages if s['type'] == 'preset']
            row['repairable'] = True
            resolved, _ = self.resolver.expand(path)
            row['action'] = bool(resolved and resolved[-1].suffix == '.action')
            if resolved and isinstance(resolved[0], Luna):
                row['editing'] = resolved[0].mode
                try:
                    self.home.check_luna(name, resolved[0])
                except ValueError:
                    row['needs_approval'] = True
        except (OSError, ValueError, RecursionError) as exc:
            row['error'] = str(exc) or 'Cannot read this pipeline'
        return row

    def stamp(self, name):
        # Editing a linked child can affect the complete calling graph, including
        # a sibling which may already deliver an action. Unrelated folders stay independent.
        covered = set()
        for caller in _reachable(name, self.callers):
            covered.update(_reachable(caller, self.graph))
        versions = [(n, self.versions.get(n)) for n in sorted(covered)]
        selection = self.selection if self.rows[name]['active'] else None
        return hashlib.sha256(repr((versions, selection)).encode()).hexdigest()

    def document(self, name):
        row = self.rows.get(name)
        if row is None:
            raise Changed('That pipeline is no longer available')
        if not row['repairable']:
            raise ValueError(row['error'])
        path = self.paths[name]
        if not row['error']:
            local = self.resolver.sources[path][1]
            revision = chain._revision(self.resolver.sources)
        else:
            # A missing reference should be removable without hand-editing JSON.
            local, revision = chain._files(path), None
        doc = dict(name=name, input=self.home.input_method() or DEFAULT_INPUT, revision=revision,
                   stages=row['stages'], files=[_link(n, [p], source_files.python_script(p))
                                                for n, p in local.items()],
                   presets=[_link(n, self.resolver.compiled[self.paths[n]][0], r['kind'] == 'python')
                            for n, r in self.rows.items() if n != name and not r['error'] and r['editing'] == 'off'])
        return {**row, **doc, 'entries': row['files'], 'stamp': row['revision'],
                'references': {k: r['revision'] for k, r in self.rows.items() if k != name}}


def catalog(home):
    with chain.lock(home, shared=True):
        return list(Library(home).rows.values())


def document(home, name):
    with chain.lock(home, shared=True):
        return Library(home).document(name)


def _file(path, doc, filename):
    entry = next((e for e in doc['entries'] if e['name'] == filename and e['editable']), None)
    if not entry:
        raise ValueError('Choose an editable Python script or its prompt in this document')
    return (path if path.is_dir() else path.parent) / filename, entry['kind']


def read(home, name, filename):
    with chain.lock(home, shared=True):
        library_view = Library(home)
        doc = library_view.document(name)
        path = library_view.paths[name]
        item, kind = _file(path, doc, filename)
        return dict(source=source_files.read(item), stamp=doc['stamp'], kind=kind)


def _validate_filename(name):
    if (not isinstance(name, str) or not name or name.strip() != name or not name.isprintable()
            or name.startswith('.') or '/' in name or '\\' in name or len(name.encode()) > 220):
        raise ValueError('Use a visible file name without path separators')


def _prepare(path, doc, changes):
    if not isinstance(changes, list) or len(changes) > 128:
        raise ValueError('Expected up to 128 file changes')
    prepared = {}
    for edit in changes:
        if not isinstance(edit, dict) or edit.keys() != {'name', 'source', 'original'}:
            raise ValueError('Expected the filename, original text and new text')
        name, source, original = edit['name'], edit['source'], edit['original']
        _validate_filename(name)
        if name in prepared:
            raise ValueError(f'More than one edit for {name}')
        if original is None:
            if path.is_dir():
                target = path / name
                if name != 'system-prompt.md' and not name.endswith('.py'):
                    raise ValueError('New files must be a Python script or system-prompt.md')
                kind = 'python' if name.endswith('.py') else 'prompt'
            elif (source_files.python_script(path) and name == path.with_suffix('.md').name
                  and source_files.paired_prompt(source_files.read(path))
                  and not any(p != path and p.with_suffix('.md').name == name and source_files.python_script(p)
                              for p in path.parent.iterdir())):
                target, kind = path.parent / name, 'prompt'
            else:
                raise ValueError('A shared script may only add its own prompt')
            if os.path.lexists(target) or source is None:
                raise Changed(f'{name} already exists or is unavailable')
        else:
            target, kind = _file(path, doc, name)
            if source_files.read(target) != original:
                raise Changed(f'{name} changed on disk. Compare the saved version first.')
        if source is None:
            if not path.is_dir():
                raise ValueError('Use Move to Trash for a shared file')
        elif not isinstance(source, str) or len(source.encode()) > source_files.MAX_SOURCE or '\0' in source:
            raise ValueError('Expected text up to 256 KiB')
        elif kind == 'python':
            source_files.check_python(name, source)
            if path.is_file() and source_files.paired_prompt(source) and not _companion(path):
                _check_stem(path, paired=True, exclude=path)
        if source != original:
            prepared[name] = (target, source, 0o700 if kind == 'python' else 0o600)
    return prepared


def _write_manifest(target, path, stages):
    if path.is_file():
        stages = [{'type': 'file', 'name': 'self'} if s['type'] == 'file' else s for s in stages]
    content = json.dumps({'version': 1, 'stages': stages}, ensure_ascii=False, indent=2)
    files.save(target, content + '\n')


def _check_plan(view, doc, proposed, fileset, *, native, allow_luna, allow_action):
    """Validate in memory, including all healthy parents that will use the new version."""
    path = view.paths[doc['name']]
    resolver = chain._Resolver(view.home)
    after, _ = resolver.expand(path, proposed, files=fileset)
    for name, row in view.rows.items():
        if name == path.name or row['error'] or name not in view.graph:
            continue
        if path.name in _reachable(name, view.graph):
            try:
                resolver.expand(view.paths[name])
            except ValueError as error:
                raise ValueError(f'Would break {name}: {error}') from error
    old_luna = doc['stages'][:1] if doc['editing'] != 'off' else []
    new_luna = proposed[:1] if after and isinstance(after[0], Luna) else []
    if old_luna != new_luna and new_luna and not native:
        raise NativeOnly('Use the native Studio to approve Luna')
    action = bool(after and after[-1].suffix == '.action')
    if doc['active'] and action != doc['action'] and not (native and allow_action):
        raise NativeOnly('Confirm the change to delivery in the native Studio')
    if doc['active'] and old_luna != new_luna and new_luna:
        if not allow_luna:
            raise NativeOnly('Confirm sending text to OpenAI in the native Studio')
        return after[0]
    return None


@contextmanager
def _idle(home):
    with ExitStack() as stack:
        try:
            stack.enter_context(chain.scripts_in_use(home, replacing=True))
        except ValueError as exc:
            raise Busy('Finish pending recordings before saving files') from exc
        yield


@contextmanager
def _publish(pairs, *, replace_existing=False):
    """Exchange prepared files under the library lock and undo on an ordinary I/O failure."""
    done = []
    try:
        for staged, target in pairs:
            exchange = replace_existing and os.path.lexists(target)
            library.rename(staged, target, exchange=exchange)
            done.append((staged, target, exchange))
        yield
    except BaseException:
        for staged, target, exchange in reversed(done):
            library.rename(target, staged, exchange=exchange)
        raise


def _stage(temp, path, prepared, proposed, write_order):
    """A folder publishes as one exchange. A standalone file's sidecar stays adjacent."""
    pairs = []
    staged = temp / path.name
    folder = path.is_dir()
    if folder and prepared:
        _copy_folder(path, staged)
    for name, (target, source, mode) in prepared.items():
        draft = staged / name if folder else temp / name
        if source is None:
            draft.unlink()
        else:
            files.save(draft, source)
            draft.chmod(mode)
        if not folder:
            pairs.append((draft, target))
    if write_order:
        if folder and prepared:
            _write_manifest(chain.manifest(staged), path, proposed)
        else:
            manifest = temp / '.order'
            _write_manifest(manifest, path, proposed)
            pairs.append((manifest, chain.manifest(path)))
    if folder and prepared:
        pairs.append((staged, path))
    return pairs


def _copy_folder(path, dest):
    for member in path.rglob('*'):
        info = member.lstat()
        if not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode) and info.st_nlink == 1):
            raise ValueError('Studio cannot duplicate linked files or special devices')
    shutil.copytree(path, dest, symlinks=True)
    chain._files(dest)  # Also reject a link that appeared during staging.


def save(home, name, stamp, stages, changes, *, native, allow_luna=False, allow_action=False, references=None):
    """Commit one document. Capture legacy order before adding a file to a folder."""
    with chain.lock(home):
        view = Library(home)
        doc = view.document(name)
        if doc['stamp'] != stamp:
            raise Changed('The pipeline, a linked file or its use changed. Compare before saving.')
        path = view.paths[name]
        proposed = doc['stages'] if stages is None else stages
        chain._validate(proposed)
        introduced = {s['name'] for s in proposed if s['type'] == 'preset'} - set(view.graph[name])
        for target in introduced:
            if (not isinstance(references, dict) or target not in references or
                    references[target] != doc['references'].get(target)):
                raise Changed(f'Review the saved version of {target} before linking it')
        prepared = _prepare(path, doc, changes)
        direct = library.active_path(home) if home.active_preset.is_symlink() else None
        if direct and any(source is None and target.resolve() == direct
                          for target, source, _ in prepared.values()):
            raise ValueError('This file is selected directly. Switch pipelines before removing it.')
        write_order = proposed != doc['stages'] or bool(path.is_dir() and doc['legacy'] and prepared)
        if not prepared and not write_order:
            return doc
        fileset = chain._files(path)
        for filename, (target, source, mode) in prepared.items():
            if source is None:
                fileset.pop(filename, None)
            elif mode == 0o700:
                fileset[filename] = target
        approval = _check_plan(view, doc, proposed, fileset, native=native, allow_luna=allow_luna,
                               allow_action=allow_action)
        if not native and doc['active'] and (prepared or proposed != doc['stages']):
            raise NativeOnly('Review changes to a pipeline in use in the native Studio.')
        with TemporaryDirectory(dir=home.presets, prefix='.studio-') as directory:
            pairs = _stage(Path(directory), path, prepared, proposed, write_order)
            # Nothing blocks a running script until the actual replacement.
            with _idle(home) if prepared else nullcontext():
                final = Library(home)
                if (name not in final.paths or final.stamp(name) != stamp
                        or any(t not in final.paths or final.stamp(t) != references[t] for t in introduced)):
                    raise Changed('The pipeline changed while preparing the save')
                with _publish(pairs, replace_existing=True):
                    if approval:
                        home.approve_luna(name, approval)
                    return Library(home).document(name)


def _checked(home, name, stamp):
    view = Library(home)
    if name in view.rows and name not in view.paths:
        raise ValueError(view.rows[name]['error'])
    if name not in view.paths or view.rows[name]['revision'] != stamp:
        raise Changed('The selected item changed since it was reviewed')
    return view.paths[name]


def create(home, name):
    """An empty order is deliberate. Adding a file does not schedule it."""
    with chain.lock(home), TemporaryDirectory(dir=home.presets, prefix='.new-') as directory:
        target = library.new_path(home, name)
        staged = Path(directory) / 'pipeline'
        staged.mkdir(mode=0o700)
        _write_manifest(staged / '.chain.json', staged, [])
        library.rename(staged, target)
        return Library(home).document(name)


def _check_stem(target, *, paired, exclude=None):
    """Do not adopt a stranger's text or displace the owner of a paired prompt."""
    neighbor = target.with_suffix('.md')
    if paired and (target == neighbor or os.path.lexists(neighbor)):
        raise ValueError('Choose a different name to keep the paired prompt separate')
    for other in target.parent.iterdir():
        if (other == exclude or other.name.startswith('.') or other.with_suffix('.md') != neighbor
                or not source_files.python_script(other)):
            continue
        if paired or _companion(other):
            raise ValueError('That name conflicts with another script’s prompt')


def _parts(source, target):
    """Keep a standalone program, its order and its prompt together."""
    pairs = [(source, target)]
    if source.is_file():
        if (source.suffix == '.action') != (target.suffix == '.action'):
            raise ValueError('Keep the final command designation when renaming')
        if chain.has_manifest(source):
            pairs.append((chain.manifest(source), chain.manifest(target)))
        if source_files.python_script(source):
            _check_stem(target, paired=source_files.paired_prompt(source_files.read(source)))
        if prompt := _companion(source):
            sibling = target.with_suffix('.md')
            if (sibling == target or sibling == prompt or os.path.lexists(sibling)
                    or any(source_files.python_script(p) and p.with_suffix('.md') == sibling
                           for p in target.parent.iterdir())):
                raise ValueError('Choose a different name to keep the paired prompt separate')
            pairs.append((prompt, sibling))
    return pairs


def duplicate(home, name, stamp, new_name):
    with chain.lock(home), TemporaryDirectory(dir=home.presets, prefix='.copy-') as directory:
        source = _checked(home, name, stamp)
        target = library.new_path(home, new_name)
        pairs = []
        for index, (item, dest) in enumerate(_parts(source, target)):
            staged = Path(directory) / str(index)
            if item.is_dir():
                _copy_folder(item, staged)
            else:
                if item.is_symlink() or item.lstat().st_nlink != 1:
                    raise ValueError('Cannot copy a linked file')
                shutil.copy2(item, staged, follow_symlinks=False)
            pairs.append((staged, dest))
        _checked(home, name, stamp)
        # Make a shared entry selectable only after its companion is present.
        with _publish(reversed(pairs)):
            return Library(home).document(new_name)


def rename(home, name, stamp, new_name):
    with chain.lock(home), _idle(home):
        source = _checked(home, name, stamp)
        chain.check_unreferenced(home, name)
        target = library.new_path(home, new_name)
        active = library.active_path(home)
        if active is not None and active.is_relative_to(source.resolve()):
            raise ValueError('Switch to another pipeline before renaming the one in use')
        with _publish(_parts(source, target)):
            return Library(home).document(new_name)


def _trash_root(home):
    root = home.presets / '.trash'
    root.mkdir(mode=0o700, exist_ok=True)
    info = root.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('Studio Trash needs a private folder')
    return root


def trash(home, name, stamp):
    """Move the entire document. The receipt allows an explicit restore without overwriting."""
    with chain.lock(home), _idle(home):
        source = _checked(home, name, stamp)
        chain.check_unreferenced(home, name)
        active = library.active_path(home)
        if active is not None and active.is_relative_to(source.resolve()):
            raise ValueError('Switch to another pipeline before removing the one in use')
        folder = Path(mkdtemp(dir=_trash_root(home), prefix='item-'))
        dest = folder / 'files'
        dest.mkdir(mode=0o700)
        files.save(folder / 'name', name)
        pairs = _parts(source, dest / name)
        with _publish(pairs):
            return dict(id=folder.name, name=name)


def restore(home, ident):
    _validate_filename(ident)
    if not ident.startswith('item-'):
        raise ValueError('Choose a Studio Trash item')
    with chain.lock(home):
        folder = _trash_root(home) / ident
        contents = folder / 'files'
        if folder.is_symlink() or contents.is_symlink():
            raise ValueError('Cannot restore through a link')
        name = source_files.read(folder / 'name')
        target = library.new_path(home, name)
        source = contents / name
        if source.is_symlink() or not (source.is_dir() or executable(source)):
            raise ValueError('Missing or invalid Trash item')
        pairs = _parts(source, target)
        if any(os.path.lexists(dest) for _, dest in pairs):
            raise Changed('A file with this name already exists')
        with _publish(reversed(pairs)):
            restored = Library(home).document(name)
        contents.rmdir()
        (folder / 'name').unlink()
        folder.rmdir()
        return restored


def create_script(home, name, source):
    _validate_filename(name)
    if not name.endswith('.py'):
        raise ValueError('Choose a .py name for the new script')
    source_files.check_python(name, source)
    with chain.lock(home), TemporaryDirectory(dir=home.presets, prefix='.script-') as directory:
        target = library.new_path(home, name)
        _check_stem(target, paired=source_files.paired_prompt(source))
        staged = Path(directory) / name
        files.save(staged, source)
        staged.chmod(0o700)
        library.rename(staged, target)
        return Library(home).document(name)
