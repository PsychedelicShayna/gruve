"""The scripts and prompts that a pipeline uses: whose they are, saving them and trying them.

Nothing here needs Qt. Every function that takes a home reads or writes files, so it belongs in a worker.
"""
from dataclasses import dataclass, field
from pathlib import Path
from time import monotonic

from ..filter_studio import nodes, trials
from ...core import paths
from ...core.signin import keys
from ...shape.filters import chain, gallery, source_files

OWN, USED, LINKED, OTHER = 'own', 'used', 'linked', 'other'
SERVICES = {'openai': 'OpenAI', 'anthropic': 'Anthropic'}
UNEDITABLE = {
    'python': 'too large, or linked from elsewhere', 'prompt': 'too large, or linked from elsewhere',
    'action': 'a final command', 'executable': 'not Python', 'file': 'not a script or prompt', 'folder': 'a folder',
}


@dataclass(frozen=True)
class ScriptFile:
    """One file, as seen from the pipeline that is being edited."""
    owner: str                 # The pipeline whose folder it is in, or for a shared file its script.
    name: str
    kind: str                  # 'python', 'prompt', or one that cannot be edited here.
    group: str                 # OWN, USED (shared, and a step here), LINKED or OTHER.
    in_folder: bool = True
    steps: tuple = ()          # The numbers of the steps that run it, or that link to its pipeline.
    users: tuple = ()          # Every pipeline that a change to it reaches.
    active: bool = False       # Dictation uses it now.
    prompt: str = ''           # What a script that calls a model reads its instructions from.
    readers: tuple = ()        # The scripts that read this prompt.
    model: dict | None = None  # What source_files.model_info says about the version on disk.
    exists: bool = True
    editable: bool = True

    @property
    def key(self):
        return self.owner, self.name

    @property
    def path(self):
        return f'presets/{self.owner}/{self.name}' if self.in_folder else f'presets/{self.name}'

    @property
    def is_shared(self):
        return not self.in_folder

    @property
    def stage(self):
        """The step that runs this file here, or the one that leads to it."""
        if self.group == LINKED:
            return {'type': 'preset', 'name': self.owner}
        script = self.name if self.kind == 'python' else (*self.readers, self.name)[0]
        return {'type': 'file', 'name': script} if self.group == OWN else {'type': 'preset', 'name': self.owner}

    @property
    def can_be_step(self):
        return self.kind == 'python' and self.exists and self.group != LINKED

    def tell_role(self):
        """What the list says about it, in a few words."""
        if not self.editable:
            return UNEDITABLE.get(self.kind, 'not text')
        if self.kind == 'prompt':
            return 'prompt' if self.exists else 'missing prompt'
        if self.steps:
            return ('step ' if len(self.steps) == 1 else 'steps ') + ', '.join(map(str, self.steps))
        if self.group == OTHER:
            return f'used by {len(self.users)}' if self.users else 'not used yet'
        return 'not a step'

    def tell_owner(self):
        return {OWN: f'Belongs to {self.owner}', LINKED: f'Belongs to {self.owner}, which is linked here'}.get(
            self.group, 'Shared by all pipelines')

    def tell_reach(self):
        """Whom a change concerns, for before it is saved."""
        users = [name for name in self.users if name != self.owner or self.group != OWN]
        if not self.users:
            told = 'No pipeline uses it yet.'
        elif not users:
            told = 'Only this pipeline uses it.'
        else:
            told = f'{"Also used" if self.group == OWN else "Used"} by {join_names(users)}.'
        return told + (' Saving changes your next recording.' if self.active else '')


@dataclass(frozen=True)
class Owner:
    """What was known about a pipeline or shared script when its files were listed."""
    stamp: str
    users: tuple
    active: bool


@dataclass(frozen=True)
class Survey:
    pipeline: str
    files: tuple = ()
    owners: dict = field(default_factory=dict)
    document: dict | None = None  # That of the pipeline, unless it cannot be read.
    has_folder: bool = False      # Whether the pipeline can hold files of its own.

    def find(self, key):
        return next((file for file in self.files if file.key == tuple(key)), None)

    def find_step(self, step):
        """The script of a step, or the first one of a pipeline that it links to."""
        name = self.pipeline if step['type'] == 'file' else step['name']
        scripts = [file for file in self.files if file.owner == name and file.kind == 'python' and file.editable]
        return next((file for file in scripts if file.name == step['name']), scripts[0] if scripts else None)

    def find_script(self, file):
        """The script that a file is about: itself, or the one that reads this prompt."""
        if file.kind == 'python':
            return file
        return next((other for name in file.readers if (other := self.find((file.owner, name)))), None)


@dataclass(frozen=True)
class Outcome:
    """How saving went."""
    kind: str                # 'saved', 'busy', or 'changed' when someone else changed it first.
    survey: Survey | None = None
    changed: bool = False    # Whether the pipeline was no longer the one that the timeline shows.
    theirs: dict = field(default_factory=dict)  # Files that differ on disk now, with their text or None.


def join_names(names, most=4):
    """'a, b and c', or 'a, b, c and 5 more'."""
    names = list(names)
    if len(names) > most:
        names = [*names[:most - 1], f'{len(names) - most + 1} more']
    return ' and '.join(filter(None, [', '.join(names[:-1]), names[-1]])) if names else ''


# Listing -----------------------------------------------------------------------------------


def _follow_links(rows, pipeline, steps):
    """Where each step leads: the numbers of the steps for each file, and the other owners in order."""
    numbers, others = {}, {}

    def add(owner, name, number):
        numbers.setdefault((owner, name), {})[number] = True

    def follow(name, number, seen):
        row = rows.get(name)
        if row is None or name in seen or name == pipeline:
            return
        others[name] = row
        if row['kind'] == 'python':
            add(name, name, number)
            return
        for stage in row['stages']:
            if stage['type'] == 'file':
                add(name, stage['name'], number)
            elif stage['type'] == 'preset':
                follow(stage['name'], number, {*seen, name})

    for number, step in enumerate(steps, 1):
        if step['type'] == 'file':
            add(pipeline, step['name'], number)
        elif step['type'] == 'preset':
            follow(step['name'], number, set())
    return numbers, others


def _list_files(row, group, numbers):
    """The files of one owner: each script with its prompt, in the order of the steps, then the others."""
    owner, entries = row['name'], {entry['name']: entry for entry in row['files']}
    users = tuple(row['callers']) if row['kind'] == 'python' else (owner, *row['callers'])
    readers = {}
    for entry in row['files']:
        if entry.get('prompt'):
            readers.setdefault(entry['prompt'], []).append(entry['name'])
    if row['kind'] == 'python' and len(entries) == 2:  # A paired prompt of a script that is not a known one.
        readers = readers or {next(name for name in entries if name != owner): [owner]}

    def describe(name, entry):
        return ScriptFile(
            owner, name, entry['kind'], group, in_folder=row['folder'], steps=tuple(numbers.get((owner, name), ())),
            users=users, active=row['active'], prompt=entry.get('prompt', ''), readers=tuple(readers.get(name, ())),
            exists=name in entries, editable=entry['editable'], model=entry.get('model'))

    def order(name):
        return min(numbers.get((owner, name), {len(numbers) + 200: True})), name

    listed = {}
    for name in sorted((name for name, entry in entries.items() if entry['kind'] == 'python'), key=order):
        listed[name] = describe(name, entries[name])
        prompt = entries[name].get('prompt')
        if prompt and prompt not in listed:
            listed[prompt] = describe(prompt, entries.get(prompt, {'kind': 'prompt', 'editable': True}))
    for name, entry in entries.items():
        if name not in listed and (group == OWN or entry['editable']):
            listed[name] = describe(name, entry)
    return sorted(listed.values(), key=lambda file: not file.editable)


def survey(home, pipeline, steps=None):
    """List everything that can be edited from a pipeline, with its steps as they are in the draft."""
    with chain.lock(home, shared=True):
        library = gallery.Library(home)
        rows, row = library.rows, library.rows.get(pipeline)
        try:
            document = library.document(pipeline) if row else None
        except (OSError, ValueError):
            document = None
    numbers, others = _follow_links(rows, pipeline, row['stages'] if row and steps is None else steps or ())
    listed = [(row, OWN)] if row and row['kind'] != 'python' else []
    listed += [(other, USED) for other in others.values() if other['kind'] == 'python']
    listed += [(other, LINKED) for other in others.values() if other['kind'] != 'python']
    listed += [(other, OTHER) for name, other in rows.items() if other['kind'] == 'python' and name not in others]
    return Survey(
        pipeline, tuple(file for owner, group in listed for file in _list_files(owner, group, numbers)),
        {name: Owner(other['revision'], tuple(other['callers']), other['active']) for name, other in rows.items()},
        document, bool(row and row['folder']))


def read(home, file):
    """The text on disk, or None for a prompt that is still to be written."""
    return gallery.read(home, file.owner, file.name)['source'] if file.exists else None


# The text of a script ----------------------------------------------------------------------


def unwrap(source):
    """What to show of a script: the function alone, if GRUVE's plain wrapper is all that is around it."""
    body = nodes.function_body(source)
    return source if body is None else body


def is_function(text):
    """Whether this is a function that still needs the wrapper, and not a whole script."""
    return not text.startswith('#!')


def wrap(text):
    return nodes.executable(text) if is_function(text) else text


def find_mistake(text):
    """The row and message of what keeps this from being Python, or None. It is not run."""
    try:
        compile(text, 'script.py', 'exec', dont_inherit=True)
    except SyntaxError as mistake:
        return max((mistake.lineno or 1) - 1, 0), str(mistake.msg)
    except ValueError as mistake:
        return 0, str(mistake)
    return None


# Saving ------------------------------------------------------------------------------------


def make_change(name, original, source):
    return {'name': name, 'original': original, 'source': source}


def _find_theirs(home, owner, changes):
    """Which of these files are no longer as they were when they were opened."""
    theirs = {}
    for change in changes:
        try:
            current = gallery.read(home, owner, change['name'])['source']
        except (OSError, ValueError):
            current = None
        if current != change['original']:
            if change['original'] is None:
                raise ValueError(f'{change["name"]} already exists. Choose another name.')
            theirs[change['name']] = current
    return theirs


def save(home, seen, owner, changes, *, steps=None, known=None):
    """Save files of one owner together, or none of them.

    `seen` is the survey that the person decided on, and `known` the document that the timeline shows. If
    something else in the library changed, but neither these files nor who uses them, that is no reason
    to ask again.
    """
    for _ in range(3):
        try:
            gallery.save(home, owner, seen.owners[owner].stamp, None, changes, native=True)
        except gallery.Busy:
            return Outcome('busy')
        except gallery.Changed:
            theirs, latest = _find_theirs(home, owner, changes), survey(home, seen.pipeline, steps)
            before, now = seen.owners[owner], latest.owners.get(owner)
            if theirs or now is None or (now.users, now.active) != (before.users, before.active):
                return Outcome('changed', latest, theirs=theirs)
            seen = latest
        else:
            return Outcome('saved', survey(home, seen.pipeline, steps), _differs(seen, known))
    return Outcome('changed', survey(home, seen.pipeline, steps))


def _differs(seen, known):
    """Whether the pipeline, or something that it uses, is no longer as in this document."""
    if known is None or seen.document is None:
        return known is not None
    key = 'stamp' if 'stamp' in known else 'revision'  # A revision also covers pipelines that are not used here.
    return seen.document[key] != known[key]


def create(home, seen, name, source, *, shared, steps=None, known=None):
    """Write a new script, into the folder of the pipeline or for all of them."""
    if not shared:
        return save(home, seen, seen.pipeline, [make_change(name, None, source)], steps=steps, known=known)
    changed = _differs(survey(home, seen.pipeline, steps), known)
    gallery.create_script(home, name, source)
    return Outcome('saved', survey(home, seen.pipeline, steps), changed)


def duplicate(home, seen, file, name, changes, *, steps=None, known=None):
    """Copy a shared script together with the prompt that is named after it, and save the edits in the copy."""
    changed = _differs(survey(home, seen.pipeline, steps), known)
    document = gallery.duplicate(home, file.owner, seen.owners[file.owner].stamp, name)
    names = {file.name: name}
    renamed = [{**change, 'name': names.get(change['name'], Path(name).with_suffix('.md').name)} for change in changes]
    if renamed:
        gallery.save(home, name, document['stamp'], None, renamed, native=True)
    return Outcome('saved', survey(home, seen.pipeline, steps), changed)


# Trying ------------------------------------------------------------------------------------


def attempt(home, file, changes, sample, cancelled):
    """Run a script on a sample in the offline sandbox. Nothing is saved. Says what came out, or why nothing did."""
    began = monotonic()
    if not file.exists and file.is_shared:
        ran = nodes.preview(changes[0]['source'], sample, cancelled)
        output, reason, code = str(ran['output']), str(ran['stderr']).strip(), ran['exit']
        outcome = 'skipped' if ran.get('skipped') else 'failed' if code else 'ok'
        if outcome == 'failed':
            reason = reason or f'The script ended with code {code}.'
        elif outcome == 'ok' and not output.strip():
            outcome, reason = 'failed', 'No text returned'
        return {'outcome': outcome, 'output': output, 'reason': reason, 'ms': round(1000 * (monotonic() - began))}
    if file.exists:
        stamp = gallery.read(home, file.owner, file.name)['stamp']
    else:
        stamp = gallery.document(home, file.owner)['stamp']
    result = trials.offline(home, file.owner, stamp, [{'type': 'file', 'name': file.name}], changes, sample, cancelled)
    return {**result['steps'][0], 'omitted': result['omitted']}


def find_sending_problem(home, provider):
    """Why a real test cannot be sent now, or ''. This tells only whether there is a key."""
    if Path(home.root).resolve() != paths.settings_folder().resolve():
        return 'This window uses other settings than your keys belong to, so it cannot send a test.'
    if keys.availability().get(provider) != 'stored':
        return f'There is no usable {SERVICES[provider]} key yet. Add it with: gruve keys set {provider}'
    return ''


def build_request(home, file, source, prompts, sample):
    """All that a real test would send, for the person to look at. Nothing is sent or run by this.

    `source` is the draft of the script, or None for the one on disk. `prompts` has the drafts of prompts by name.
    """
    source = read(home, file) if source is None else source
    details = source_files.model_info(source)
    if not details:
        raise ValueError('Only scripts that GRUVE recognizes can be tested with their model.')
    if problem := find_sending_problem(home, details['provider']):
        raise ValueError(problem)
    name = Path(file.name).with_suffix('.md').name if source_files.paired_prompt(source) else 'system-prompt.md'
    prompt = prompts[name] if name in prompts else gallery.read(home, file.owner, name)['source']
    return trials.review(source, prompt, sample)


def configure(source, changes):
    """Other model settings in a script, and what had to change along with them."""
    try:
        return source_files.configure(source, changes), ''
    except ValueError:
        details = source_files.model_info(source)
        if not details or details['provider'] != 'anthropic' or 'thinking' in changes:
            raise
        changed = source_files.configure(source, {**changes, 'thinking': 'adaptive'})
        return changed, 'This model thinks by itself, so Thinking is set to Adaptive.'
