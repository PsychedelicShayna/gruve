"""Try a Studio draft without saving it, calling its providers or delivering its result."""
from dataclasses import dataclass, field
import os
from pathlib import Path
from time import monotonic

from . import nodes
from ...core.files import executable
from ...shape.filters import chain, cleanup, gallery, inspection, source_files
from ...shape.filters.stages import Luna, Transform

_MAX_TEXT = 256 * 1024
_MAX_FILES = 4 * 1024 * 1024
_MAX_TRACE = 4 * 1024 * 1024
_SERVICES = {'openai': 'OpenAI', 'anthropic': 'Anthropic'}


@dataclass(frozen=True)
class Script:
    source: str | None = field(default=None, repr=False)
    companions: dict = field(default_factory=dict, repr=False)
    provider: str | None = None
    model: str | None = None


def _snapshot(home, name, stamp, stages, changes, references):
    """Resolve links and take bounded copies. Release the lock before any trial work."""
    with chain.lock(home, shared=True, timeout=1):
        view = gallery.Library(home)
        plan = gallery.draft(view, name, stamp, stages, changes, references)
        sequence, _ = chain._Resolver(home).expand(view.paths[name], plan.stages, files=plan.files)
        drafts = {path: text for path, text, _ in plan.edits.values()}
        scripts, folders = {}, {}
        budget = _MAX_FILES

        def read(path):
            nonlocal budget
            text = drafts[path] if path in drafts else source_files.read(path)
            if text is not None:
                budget -= len(text.encode())
                if budget < 0:
                    raise ValueError('Try supports up to 4 MiB of scripts and text files')
            return text

        def companions(owner, paths):
            if owner not in folders:
                content = {}
                for path in paths:
                    if path.name.startswith('.') or path.suffix not in ('.txt', '.md'):
                        continue
                    if path.is_symlink() or executable(path) or path in drafts and drafts[path] is None:
                        continue
                    if path not in drafts and not path.is_file():
                        continue
                    if len(content) >= 32:
                        raise ValueError('Try supports up to 32 text files per pipeline')
                    content[path.name] = read(path)
                folders[owner] = content
            return folders[owner]

        for step in sequence:
            if not isinstance(step, Path) or step in scripts or step.suffix == '.action':
                continue
            if step not in drafts and not source_files.python_script(step):
                scripts[step] = Script()
                continue
            source = read(step)
            if model := source_files.model_info(source):
                scripts[step] = Script(provider=model['provider'], model=model['model'])
                continue
            folder = step.parent
            if folder == home.presets:
                # A shared file does not get the other shared scripts' fixtures.
                prompt = step.with_suffix('.md')
                allowed = source_files.paired_prompt(source) and (
                    prompt in drafts or source_files.companion(step) == prompt)
                text = companions(step, [prompt] if allowed else [])
            else:
                text = companions(folder, set(folder.iterdir()) | {p for p in drafts if p.parent == folder})
            scripts[step] = Script(source, text)
    return sequence, scripts


def _check_text(value):
    if not isinstance(value, str) or '\0' in value or len(value.encode()) > _MAX_TEXT:
        raise ValueError('Use text up to 256 KiB for each sample and result')
    return value


def _transform(step, text):
    if step.type == 'replace':
        growth = len(step.replace.encode()) - len(step.find.encode())
        if growth > 0 and len(text.encode()) + text.count(step.find) * growth > _MAX_TEXT:
            raise ValueError('Replacement would exceed 256 KiB')
    return _check_text(step.apply(text))


def _run(step, scripts, text, cancelled, deadline):
    if isinstance(step, Luna):
        return 'luna', text, 'Needs OpenAI, skipped offline'
    if isinstance(step, Transform):
        return 'builtin', _transform(step, text), ''
    if step.suffix == '.action':
        return 'command', text, 'Final commands never run in Try'
    script = scripts[step]
    if script.provider:
        return 'provider', text, f'Needs {_SERVICES[script.provider]}, skipped offline'
    if script.source is None:
        return 'custom', text, 'Only Python scripts can run offline'
    result = nodes.preview(script.source, text, cancelled, filename=step.name,
                           companions=script.companions, deadline=deadline)
    if result.get('skipped'):
        return 'custom', text, result['stderr']
    if result['exit']:
        reason = result['stderr'].strip()[-1024:] or f"Script exited with code {result['exit']}"
        raise ValueError(reason)
    return 'python', _check_text(result['output']), ''


def offline(home, name, stamp, stages, changes, sample, cancelled=None, *, references=None):
    """Pass through the input of skipped steps and mark all dependent results."""
    text = _check_text(sample)
    sequence, scripts = _snapshot(home, name, stamp, stages, changes, references)
    rows, substituted, stopped = [], False, False
    remaining = _MAX_TRACE
    deadline = monotonic() + 20
    for step in sequence:
        if cancelled is not None and cancelled.is_set():
            raise ValueError('Sample stopped')
        start = monotonic()
        row = dict(name=inspection.label(step), substituted=substituted)
        if isinstance(step, Path):
            row.update(owner=step.name if step.parent == home.presets else step.parent.name, filename=step.name)
        if stopped:
            row.update(kind='pending', outcome='skipped', ms=0, reason='A previous step failed')
        else:
            try:
                if start >= deadline:
                    raise ValueError('This trial took too long')
                kind, output, reason = _run(step, scripts, text, cancelled, deadline)
                if not reason and not output.strip():
                    raise ValueError('No text returned')
                remaining -= len(output.encode())
                if remaining < 0:
                    raise ValueError('Step results exceed 4 MiB. Try a shorter sample.')
                text = output
                row.update(kind=kind, outcome='skipped' if reason else 'ok', reason=reason, output=output)
                if kind == 'provider':
                    row.update(provider=scripts[step].provider, model=scripts[step].model)
                if reason and kind != 'command':
                    substituted = True
            except (OSError, ValueError) as error:
                if cancelled is not None and cancelled.is_set():
                    raise ValueError('Sample stopped') from None
                stopped = True
                row.update(kind='python' if isinstance(step, Path) else 'builtin',
                           outcome='failed', reason=str(error))
            row['ms'] = round(1000 * (monotonic() - start))
        rows.append(row)
    return dict(name=name, steps=rows, output=text if not stopped else '', substituted=substituted, ok=not stopped)

@dataclass(frozen=True)
class Review:
    """The exact, inert data to display in the native confirmation."""
    provider: str
    model: str
    effort: str
    tier: str | None
    thinking: str | None
    prompt: str = field(repr=False)
    sample: str = field(repr=False)


def review(source, prompt, sample):
    """Take the effective form values once. Never import or run a draft for a real test."""
    details = source_files.model_info(source)
    if not details:
        raise ValueError('An online test requires a recognized cleanup script')
    for setting, variable in details.get('overrides', {}).items():
        details[setting] = os.getenv(variable, details[setting])
    source_files.validate_settings(details)
    prompt = _check_text(prompt)
    sample = _check_text(sample).strip()
    if not prompt.strip() or not sample:
        raise ValueError('Add both a sample and the instructions to review')
    return Review(details['provider'], details['model'], details['effort'], details.get('tier'),
                  details.get('thinking'), prompt, sample)


def send(request, *, approved=False):
    """Called by native Studio only, after confirming this exact immutable Review."""
    if type(request) is not Review or approved is not True:
        raise ValueError('Review and approve the sample and instructions before sending')
    options = dict(tier=request.tier) if request.provider == 'openai' else dict(thinking=request.thinking)
    return _check_text(cleanup.clean(request.sample, provider=request.provider, model=request.model,
                                     prompt=request.prompt, effort=request.effort, **options))
