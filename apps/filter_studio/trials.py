"""Try a Studio draft without saving it, calling its providers or delivering its result."""
from contextlib import suppress
from dataclasses import asdict, dataclass, field
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
from time import monotonic

from . import nodes
from ...core.files import executable
from ...core.paths import PACKAGE
from ...core.process import remember
from ...post.endpoints import PostError
from ...shape.filters import chain, gallery, inspection, source_files
from ...shape.filters.stages import Luna, Transform

_MAX_TEXT = 256 * 1024
_MAX_FILES = 4 * 1024 * 1024
_MAX_TRACE = 4 * 1024 * 1024
TIMEOUT = 55   # Seconds for one real test, as a whole.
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
        omitted = []
        budget = _MAX_FILES

        def read(path, available=_MAX_FILES):
            nonlocal budget
            text = drafts[path] if path in drafts else source_files.read(path)
            if text is not None:
                size = len(text.encode())
                if size > min(budget, available):
                    raise ValueError('Too much text for a single trial')
                budget -= size
            return text

        def companions(owner, paths):
            if owner not in folders:
                content = {}
                remaining = 1024 * 1024
                # The standard prompt gets first choice of the fixture space.
                for path in sorted(paths, key=lambda p: (p.name != 'system-prompt.md', p.name)):
                    if path.name.startswith('.') or path.suffix not in ('.txt', '.md'):
                        continue
                    if path.is_symlink() or executable(path) or path in drafts and drafts[path] is None:
                        continue
                    if path not in drafts and not path.is_file():
                        continue
                    try:
                        gallery._validate_filename(path.name, limit=255)
                        if len(content) >= 32:
                            raise ValueError('Extra fixture')
                        text = read(path, remaining)
                    except (OSError, ValueError):
                        if len(omitted) < 32:
                            omitted.append(f'{owner.name}/{path.name}')
                        continue
                    remaining -= len(text.encode())
                    content[path.name] = text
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
            scripts[step] = Script(source)

        # All required scripts have reserved space before optional text files.
        for step, script in scripts.items():
            source = script.source
            if source is None:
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
    return sequence, scripts, omitted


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
    sequence, scripts, omitted = _snapshot(home, name, stamp, stages, changes, references)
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
    return dict(name=name, steps=rows, output=text if not stopped else '', substituted=substituted,
                omitted=omitted, ok=not stopped)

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
    source_files.validate_settings(details)
    prompt = _check_text(prompt)
    sample = _check_text(sample).strip()
    if not prompt.strip() or not sample:
        raise ValueError('Add both a sample and the instructions to review')
    return Review(details['provider'], details['model'], details['effort'], details.get('tier'),
                  details.get('thinking'), prompt, sample)


def send(request, *, approved=False, cancelled=None):
    """Run only the native caller's approved request. Stop cannot recall text already sent."""
    if type(request) is not Review or approved is not True:
        raise ValueError('Review and approve the sample and instructions before sending')
    if cancelled is not None and cancelled.is_set():
        raise ValueError('Sample stopped')
    return _transmit(request, cancelled)


_COMMAND = (sys.executable, '-BPS', '-m', 'gruve.apps.filter_studio.trials')


def _transmit(request, cancelled):
    # Limit the whole exchange, including DNS and stalled event streams.
    # The native GUI worker cannot install an alarm. A private
    # pipe also keeps the sample, instructions and credentials out of argv.
    payload = json.dumps(asdict(request), ensure_ascii=False).encode()
    deadline = monotonic() + TIMEOUT
    env = {key: os.environ[key] for key in ('HOME', 'XDG_CONFIG_HOME') if key in os.environ}
    env.update(PYTHONPATH=PACKAGE, LC_ALL='C.UTF-8', PATH='/usr/bin')
    with subprocess.Popen(_COMMAND, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          env=env, start_new_session=True, cwd='/') as proc:
        remember(proc)
        try:
            while True:
                if cancelled is not None and cancelled.is_set():
                    raise ValueError('Test stopped. Text already sent cannot be recalled.')
                remaining = deadline - monotonic()
                if remaining <= 0:
                    raise ValueError('Provider test timed out')
                try:
                    output, _ = proc.communicate(payload, timeout=min(.1, remaining))
                except subprocess.TimeoutExpired:
                    payload = None  # communicate resumes the in-flight write.
                else:
                    break
        finally:
            if proc.returncode is None:
                with suppress(ProcessLookupError):
                    proc.started.send(signal.SIGKILL)
        if proc.returncode:
            raise ValueError('Could not finish the provider test')
    result = json.loads(output)
    if 'error' in result:
        raise ValueError(result['error'])
    return _check_text(result['text'])


def _call(request):
    """The same steps as a recognised script. source_files.model_info only accepts scripts that do exactly this."""
    import asyncio
    from ...post import Conversation, endpoints
    from ...shape.filters.prelude import unwrap_transcript
    chat = Conversation(system=request.prompt)
    chat.append_user(f'<transcript>\n{request.sample}\n</transcript>')
    if request.provider == 'openai':
        sending = endpoints.OPENAI_RESPONSES.send(chat, model=request.model, effort=request.effort, tier=request.tier)
    else:
        sending = endpoints.ANTHROPIC_MESSAGES.send(chat, model=request.model, effort=request.effort, thinking=request.thinking)
    text = unwrap_transcript(asyncio.run(sending).text)
    if not text:
        raise ValueError('No text returned')
    return _check_text(text)


if __name__ == '__main__':
    # Even if Studio exits, an endless provider stream cannot orphan a worker.
    signal.setitimer(signal.ITIMER_REAL, TIMEOUT)
    try:
        request = Review(**json.loads(sys.stdin.buffer.read(4 << 20)))
        reply = {'text': _call(request)}
    except PostError as exc:
        reply = {'error': str(exc)}
    except (ValueError, OSError, TypeError):
        reply = {'error': 'Invalid sample or provider result'}
    sys.stdout.buffer.write(json.dumps(reply, ensure_ascii=False).encode())
