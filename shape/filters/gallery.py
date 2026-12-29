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
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory, mkdtemp

from . import chain, inspection, library, source_files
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


def _paths(path, candidates):
    if path.is_dir():
        return sorted((p for p in path.iterdir() if not p.name.startswith('.')), key=lambda p: p.name)
    prompt = source_files.companion(path, candidates=candidates)
    return [path, prompt] if prompt else [path]


def _entries(path, candidates=None):
    for item in _paths(path, candidates):
        if item.is_symlink() or item.name == '__pycache__' and item.is_dir():
            continue
        prompt = ((item != path if path.is_file() else item.name == 'system-prompt.md')
                  and item.is_file() and not executable(item))
        entry = source_files.entry(item, prompt=prompt)
        if entry['kind'] == 'python' and entry['editable']:
            try:
                entry['model'], prompt_name = inspection.adapter(item, chain._identity(item))
                if entry['model']:
                    expected = item.with_name(prompt_name)
                    entry['prompt'] = expected.name
                    if expected.is_symlink() or not expected.is_file() or executable(expected):
                        entry['problem'] = f'Missing or invalid prompt · {expected.name}'
            except (OSError, ValueError, RecursionError):
                entry['editable'] = False
        if item.is_dir():
            entry['kind'] = 'folder'
        yield entry


def _revision(path, candidates):
    """Review editable files and execution inputs. Ignore logs and runtime caches."""
    if path.is_dir():
        info = path.lstat()
        snapshot = [(path.name, (info.st_dev, info.st_ino, info.st_mode))]
        paths = sorted(p for p in path.iterdir() if p.name in ('.chain.json', 'system-prompt.md')
                       or not p.name.startswith('.') and (p.is_symlink() or executable(p)))
    else:
        snapshot = []
        paths = [path]
        if chain.has_manifest(path):
            # Preserve the existing order of the prompt and sidecar in the
            # stamp. Without a sidecar the neighbor below covers both cases.
            paths = _paths(path, candidates)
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


class _Index:
    """Build the revision graph without compiling every pipeline or collecting model settings."""

    def __init__(self, home):
        self.home = home
        self.rows, self.graph, self.paths, self.versions = {}, {}, {}, {}
        self.active = home.preset()
        names = home.preset_names()
        self.candidates = {}
        for name in names:
            path = home.presets / name
            self.candidates.setdefault(path.with_suffix('.md'), []).append(path)
        for name in names:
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

    def _scan(self, name):
        row = dict(name=name, kind='pipeline', folder=False, files=[], stages=[], error='',
                   action=False, editing='off', needs_approval=False, legacy=False,
                   repairable=False, models=[], step_info=[], separate_preview=False)
        try:
            path = library.preset_path(self.home, name, allow_links=True)
            row['folder'] = path.is_dir()
            if row['folder'] and any(p.is_symlink() for p in path.iterdir()):
                raise ValueError(f'Pipeline {name!r} contains symlinks. Remove the links before editing.')
            self.paths[name] = path
            row['legacy'] = not chain.has_manifest(path)
            self.versions[name] = _revision(path, self.candidates[path.with_suffix('.md')])
            stages = row['stages'] = chain._read(path)
            self.graph[name] = [s['name'] for s in stages if s['type'] == 'preset']
            row['repairable'] = True
        except (OSError, ValueError, RecursionError) as exc:
            row['error'] = str(exc) or 'Cannot read this pipeline'
        return row

    def editable(self, name):
        row = self.rows.get(name)
        if row is None:
            raise Changed('That pipeline is no longer available')
        if not row['repairable']:
            raise ValueError(row['error'])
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


class Library(_Index):
    """Enrich the index with available steps, model settings and execution order."""

    def __init__(self, home):
        super().__init__(home)
        definitions = {self.paths[n]: row['stages'] for n, row in self.rows.items() if row['repairable']}
        self.resolver = chain._Resolver(home, definitions=definitions)
        for name, row in self.rows.items():
            if name in self.paths:
                self._describe(name, row)
        for name, row in self.rows.items():
            row['used_by'] = self.callers.get(name, [])
            row['callers'] = sorted(_reachable(name, self.callers) - {name})
            row['revision'] = self.stamp(name)
            local = {p['name']: p for p in row['files'] if p['kind'] in ('python', 'action', 'executable')}
            row['problems'] = [_problem(s, local, self.rows) for s in row['stages']]

    def _describe(self, name, row):
        path = self.paths[name]
        try:
            row['kind'] = source_files.kind(path) if row['legacy'] else 'pipeline'
            row['files'] = list(_entries(path, self.candidates[path.with_suffix('.md')]))
            row['models'] = [item['model'] for item in row['files'] if item.get('model')]
        except (OSError, ValueError, RecursionError) as exc:
            row['repairable'] = False
            row['error'] = str(exc) or 'Cannot read this pipeline'
        if not row['repairable']:
            return
        try:
            resolved, _ = self.resolver.expand(path)
            row['step_info'] = [inspection.describe(s, chain._identity(s) if isinstance(s, Path) else None)
                                for s in resolved]
            row['action'] = bool(resolved and resolved[-1].suffix == '.action')
            if resolved and isinstance(resolved[0], Luna):
                row['editing'] = resolved[0].mode
                try:
                    row['separate_preview'] = self.home.check_luna(name, resolved[0])
                except ValueError:
                    row['needs_approval'] = True
        except (OSError, ValueError, RecursionError) as exc:
            row['error'] = str(exc) or 'Cannot read this pipeline'

    def document(self, name):
        row = self.editable(name)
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


def _file(path, entries, filename):
    entry = next((e for e in entries if e['name'] == filename and e['editable']), None)
    if not entry:
        raise ValueError('Choose an editable Python script or its prompt in this document')
    return (path if path.is_dir() else path.parent) / filename, entry['kind']


def read(home, name, filename):
    with chain.lock(home, shared=True):
        index = _Index(home)
        index.editable(name)
        path = index.paths[name]
        chain._files(path)  # Keep the document's checks on links inside auxiliary folders.
        item, kind = _file(path, _entries(path), filename)
        return dict(source=source_files.read(item), stamp=index.stamp(name), kind=kind)


def _validate_filename(name, *, limit=220):
    if (not isinstance(name, str) or not name or name.strip() != name or not name.isprintable()
            or name.startswith('.') or '/' in name or '\\' in name or len(name.encode()) > limit):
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
            target, kind = _file(path, doc['entries'], name)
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
def _publish(pairs, *, replacing=(), guard=None):
    """Exchange prepared files under the library lock and undo on an ordinary I/O failure."""
    done = []
    try:
        # The caller holds the exclusive preset lock. A recorder can reserve
        # files after these renames, but cannot snapshot a half-finished save.
        with _idle(guard) if guard else nullcontext():
            for staged, target in pairs:
                exchange = target in replacing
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
    if folder and len(prepared) == 1 and not write_order:
        target, source, mode = next(iter(prepared.values()))
        if source is not None:
            draft = temp / target.name
            files.save(draft, source)
            draft.chmod(mode)
            return [(draft, target)]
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


def _inventory(path):
    """Guard the bytes we copy, including runtime files outside a document revision."""
    entries = {}
    size = 0
    for member in path.rglob('*'):
        info = member.lstat()
        if not (stat.S_ISDIR(info.st_mode) or stat.S_ISREG(info.st_mode) and info.st_nlink == 1):
            raise ValueError('Studio cannot duplicate linked files or special devices')
        size += info.st_size
        if len(entries) >= 8192 or size > 256 * 1024 * 1024:
            raise ValueError('This folder is too large to copy safely. Move large resources outside it first.')
        entries[member.relative_to(path)] = chain._identity(member)
    return entries


def _copy_folder(path, dest):
    _inventory(path)
    shutil.copytree(path, dest, symlinks=True)
    chain._files(dest)  # Also reject a link that appeared during staging.


def _check_prompts(doc, prepared):
    """A known cleanup must never lose its instructions as a side effect of Save."""
    for item in doc['entries']:
        if 'prompt' not in item:
            continue
        filename = item['name']
        if filename in prepared:  # A removed or rewritten script has its own check below.
            continue
        prompt = item['prompt']
        if prompt in prepared and prepared[prompt][1] is None:
            raise ValueError(f'{filename} still needs {prompt}. Keep its prompt or remove the script too.')
    for filename, (target, source, mode) in prepared.items():
        if source is None or mode != 0o700 or not source_files.model_info(source):
            continue
        prompt = (target.with_suffix('.md') if source_files.paired_prompt(source)
                  else target.with_name('system-prompt.md'))
        if prompt.name in prepared:
            present = prepared[prompt.name][1] is not None and prepared[prompt.name][2] == 0o600
        else:
            present = prompt.is_file() and not prompt.is_symlink() and not executable(prompt)
        if not present:
            raise ValueError(f'{filename} needs {prompt.name}. Add its prompt before saving.')


@dataclass(frozen=True)
class Draft:
    document: dict
    stages: list
    edits: dict
    files: dict
    introduced: set


def draft(view, name, stamp, stages, changes, references):
    """Resolve a proposed document under the caller's read lock, without publishing it."""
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
    fileset = chain._files(path)
    for filename, (target, source, mode) in prepared.items():
        if source is None:
            fileset.pop(filename, None)
        elif mode == 0o700:
            fileset[filename] = target
    return Draft(doc, proposed, prepared, fileset, introduced)


def save(home, name, stamp, stages, changes, *, native, allow_luna=False, allow_action=False, references=None,
         separate_preview=False):
    """Commit one document. Capture legacy order before adding a file to a folder."""
    with chain.lock(home, shared=True):
        view = Library(home)
        plan = draft(view, name, stamp, stages, changes, references)
        doc, proposed, prepared = plan.document, plan.stages, plan.edits
        path = view.paths[name]
        _check_prompts(doc, prepared)
        if not native and any(mode == 0o700 for _, _, mode in prepared.values()):
            raise NativeOnly('Review changes to executable scripts in the native Studio.')
        direct = library.active_path(home) if home.active_preset.is_symlink() else None
        if direct and any(source is None and target.resolve() == direct
                          for target, source, _ in prepared.values()):
            raise ValueError('This file is selected directly. Switch pipelines before removing it.')
        write_order = proposed != doc['stages'] or bool(path.is_dir() and doc['legacy'] and prepared)
        if not prepared and not write_order:
            return doc
        approval = _check_plan(view, doc, proposed, plan.files, native=native, allow_luna=allow_luna,
                               allow_action=allow_action)
        if not native and doc['active'] and (prepared or proposed != doc['stages']):
            raise NativeOnly('Review changes to a pipeline in use in the native Studio.')
        # RENAME_EXCHANGE only for targets that existed at review. A new
        # script must never replace a non-executable file created in the meantime.
        replacing = {target for target, _, _ in prepared.values() if os.path.lexists(target)}
        if not doc['legacy']:
            replacing.add(chain.manifest(path))
        copying = (path.is_dir() and prepared and
                   (write_order or len(prepared) > 1 or any(e[1] is None for e in prepared.values())))
        if copying:
            replacing.add(path)
        snapshot = _inventory(path) if copying else None

    # No preset or script lock while writing drafts or copying large folders.
    with TemporaryDirectory(dir=home.presets, prefix='.studio-') as directory:
        temp = Path(directory)
        pairs = _stage(temp, path, prepared, proposed, write_order)
        for filename, (target, source, mode) in prepared.items():
            if source is None:
                entry = _receipt(temp, name, filename)
                shutil.copy2(target, entry / 'files' / filename, follow_symlinks=False)
                pairs.append((entry, _trash_root(home) / entry.name))
        with chain.lock(home):
            final = Library(home)
            if (name not in final.paths or final.stamp(name) != stamp
                    or any(t not in final.paths or final.stamp(t) != references[t] for t in plan.introduced)
                    or snapshot is not None and _inventory(path) != snapshot):
                raise Changed('The pipeline changed while preparing the save')
            with _publish(pairs, replacing=replacing, guard=home if prepared else None):
                result = Library(home).document(name)
                if approval:
                    # Last fallible step. A failed read above rolls the files back
                    # without disturbing the original selection's approval.
                    home.approve_luna(name, approval, separate_preview=separate_preview is True)
                    result['needs_approval'] = False
                    result['separate_preview'] = separate_preview is True
                return result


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
    with chain.lock(home, shared=True):
        source = _checked(home, name, stamp)
        target = library.new_path(home, new_name)
        parts = _parts(source, target)
        snapshot = _inventory(source) if source.is_dir() else None
    with TemporaryDirectory(dir=home.presets, prefix='.copy-') as directory:
        pairs = []
        for index, (item, dest) in enumerate(parts):
            staged = Path(directory) / str(index)
            if item.is_dir():
                _copy_folder(item, staged)
            else:
                if item.is_symlink() or item.lstat().st_nlink != 1:
                    raise ValueError('Cannot copy a linked file')
                shutil.copy2(item, staged, follow_symlinks=False)
            pairs.append((staged, dest))
        with chain.lock(home):
            _checked(home, name, stamp)
            target = library.new_path(home, new_name)
            if _parts(source, target) != parts or snapshot is not None and _inventory(source) != snapshot:
                raise Changed('The original changed while it was being copied')
            # Make a shared entry selectable only after its companion is present.
            with _publish(reversed(pairs)):
                return Library(home).document(new_name)


def rename(home, name, stamp, new_name):
    with chain.lock(home):
        source = _checked(home, name, stamp)
        chain.check_unreferenced(home, name, skip_malformed=True)
        target = library.new_path(home, new_name)
        active = library.active_path(home)
        if active is not None and active.is_relative_to(source.resolve()):
            raise ValueError('Switch to another pipeline before renaming the one in use')
        with _publish(_parts(source, target), guard=home):
            return Library(home).document(new_name)


def _trash_root(home):
    root = home.presets / '.trash'
    root.mkdir(mode=0o700, exist_ok=True)
    info = root.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('Studio Trash needs a private folder')
    return root


def _receipt(parent, name, filename=None):
    folder = Path(mkdtemp(dir=parent, prefix='item-'))
    (folder / 'files').mkdir(mode=0o700)
    files.save(folder / 'name', name)
    if filename is not None:
        files.save(folder / 'member', filename)
    return folder


def _read_receipt(folder):
    contents = folder / 'files'
    if folder.is_symlink() or contents.is_symlink() or not contents.is_dir():
        raise ValueError('Cannot restore through a link or missing folder')
    name = source_files.read(folder / 'name')
    _validate_filename(name, limit=255)  # Whole pipeline names may exceed the editor limit.
    member = source_files.read(folder / 'member') if os.path.lexists(folder / 'member') else None
    if member is not None:
        _validate_filename(member)
    if not os.path.lexists(contents / (member or name)):
        raise ValueError('Missing Trash item')
    return dict(id=folder.name, name=name, filename=member, removed=folder.stat().st_mtime)


def trashed(home):
    """List complete receipts again after Studio closes, most recent first."""
    with chain.lock(home, shared=True):
        if not os.path.lexists(home.presets / '.trash'):
            return []
        rows = []
        for folder in _trash_root(home).glob('item-*'):
            with suppress(OSError, ValueError):
                rows.append(_read_receipt(folder))
        return sorted(rows, key=lambda row: row['removed'], reverse=True)


def trash(home, name, stamp):
    """Move the entire document. The receipt allows an explicit restore without overwriting."""
    with chain.lock(home):
        source = _checked(home, name, stamp)
        chain.check_unreferenced(home, name, skip_malformed=True)
        active = library.active_path(home)
        if active is not None and active.is_relative_to(source.resolve()):
            raise ValueError('Switch to another pipeline before removing the one in use')
        with TemporaryDirectory(dir=home.presets, prefix='.move-') as directory:
            folder = _receipt(Path(directory), name)
            pairs = _parts(source, folder / 'files' / name)
            pairs.append((folder, _trash_root(home) / folder.name))
            with _publish(pairs, guard=home):
                return dict(id=folder.name, name=name)


def _trash_folder(home, ident):
    _validate_filename(ident)
    if not ident.startswith('item-'):
        raise ValueError('Choose a Studio Trash item')
    folder = _trash_root(home) / ident
    if not os.path.lexists(folder):
        raise Changed('That item is no longer in Trash')
    return folder


def _restore_stamp(folder):
    inventory = chain._identity(folder), sorted(_inventory(folder).items())
    return hashlib.sha256(repr(inventory).encode()).hexdigest()


def review_restore(home, ident):
    """Bind a later approval to this receipt and every file it contains."""
    with chain.lock(home, shared=True):
        folder = _trash_folder(home, ident)
        receipt = _read_receipt(folder)
        return receipt, _restore_stamp(folder)


def restore(home, ident, *, expected=None):
    with chain.lock(home):
        folder = _trash_folder(home, ident)
        contents = folder / 'files'
        receipt = _read_receipt(folder)
        if expected is not None and expected != _restore_stamp(folder):
            raise Changed('The item in Trash changed during review. Review it again.')
        name, member = receipt['name'], receipt['filename']
        if member:
            owner = library.preset_path(home, name)
            if not owner.is_dir() or not chain.has_manifest(owner):
                raise Changed('Restore the original pipeline with an explicit order first')
            source, target = contents / member, owner / member
            if source.is_symlink() or not source.is_file() or source.lstat().st_nlink != 1:
                raise ValueError('Missing or invalid file in Trash')
            pairs = [(source, target)]
        else:
            target = library.new_path(home, name)
            source = contents / name
            if source.is_symlink() or not (source.is_dir() or executable(source)):
                raise ValueError('Missing or invalid Trash item')
            pairs = _parts(source, target)
        if any(os.path.lexists(dest) for _, dest in pairs):
            raise Changed('A file with this name already exists')
        with _publish(reversed(pairs), guard=home):
            view = Library(home)
            row = view.rows[name]
            # A malformed document belongs back on disk even if it cannot yet be edited.
            restored = view.document(name) if not row['error'] else row
        with suppress(OSError):  # An empty receipt does not undo a completed restore.
            contents.rmdir()
            (folder / 'name').unlink()
            (folder / 'member').unlink(missing_ok=True)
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
