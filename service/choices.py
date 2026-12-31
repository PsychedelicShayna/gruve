"""Review one saved pipeline and apply the same version to subsequent recordings."""

from dataclasses import dataclass, replace
import hashlib
import os

from ..core import files
from ..core.engines import RECOGNITION
from ..shape.filters import chain, library
from ..shape.filters.stages import Luna, preset_stages
from .pipeline import Pipeline, label, stamp


def timing(engine):
    route = RECOGNITION.get(engine)
    if route and route.provider == 'listener':
        return 'Unavailable'
    return 'While speaking' if route and route.words_during_capture else 'After stop'


def describe(plan):
    return dict(preset=plan.preset, delivery=plan.delivery_name,
                action=plan.action, steps=[label(stage) for stage in plan.stages],
                step_info=list(plan.step_info), plan_revision=plan.plan_revision, separate_preview=plan.separate_preview,
                editing=plan.luna.mode if plan.luna else 'off')


@dataclass(frozen=True)
class Choice:
    plan: Pipeline
    revision: str

    def public(self):
        consent = self.plan.luna.disclosure() if self.plan.luna else None
        if self.plan.luna and self.plan.luna.mode == 'preview':
            consent += (' A separate Preview window can show edits even when Words on screen is off.'
                        ' Preview changes are temporary.')
        return dict(**describe(self.plan), revision=self.revision,
                    method=self.plan.method,
                    consent=consent)


def _read(home, name, method):
    inputs = home.input_names()
    if method is None:
        method = home.input_method()
    if method not in inputs:
        raise ValueError('Choose an available delivery method')
    # A revision covers the resolved behavior and relevant script/prompt
    # identities. It never carries text, model instructions or a credential.
    if name is not None and (not isinstance(name, str) or name in ('', 'none')):
        raise ValueError('Choose a pipeline or turn processing off')
    path = library.processor_path(home, name) if name is not None else None
    stages = preset_stages(path.resolve(strict=True), root=home.presets) if path is not None else ()
    separate = False
    if stages and isinstance(stages[0], Luna) and stages[0].mode == 'preview' and home.preset() == name:
        try:
            separate = home.check_luna(name, stages[0])
        except ValueError:
            pass  # No matching approval. The user must review this selection.
    target = home.inputs / method
    plan = Pipeline(name, stages, target.resolve(strict=True), method, separate)
    signature = repr((plan, stamp(target), stamp(plan.input_method))).encode()
    return Choice(plan, hashlib.sha256(signature).hexdigest())


def review(home, name, method=None):
    """Build the confirmation from saved data, independently of the active pointer."""
    home.ensure()
    with chain.lock(home, timeout=.5, shared=True):
        return _read(home, name, method).public()


def apply(home, request, *, cancelled=None):
    """Compare and switch under the same directory lock as a recorder snapshot."""
    if type(request.get('preview', False)) is not bool:
        raise ValueError('Invalid pipeline review request')
    current = request.get('current')
    if current is not None and (not isinstance(current, dict) or type(current.get('id')) is not int
                                or type(current.get('started')) not in (int, float)):
        raise ValueError('Review the current recording before switching')
    if request.get('root') != str(home.root.resolve()):
        raise ValueError('This Studio and the service use different settings folders')
    with chain.lock(home, timeout=.5):
        if 'name' not in request or not isinstance(request.get('method'), str):
            raise ValueError('Review the pipeline and delivery method before applying')
        choice = _read(home, request['name'], request['method'])
        plan = choice.plan
        if request.get('keep_delivery') and home.input_method() != request['method']:
            raise ValueError('The delivery method changed. Review it again before applying.')
        if choice.revision != request.get('revision'):
            raise ValueError('This pipeline changed. Review it again before applying.')
        separate = request.get('separate_preview', plan.separate_preview)
        if type(separate) is not bool:
            raise ValueError('Review whether Preview can open a separate window')
        if separate != plan.separate_preview:
            if not plan.luna or plan.luna.mode != 'preview':
                raise ValueError('Select Luna Preview before authorizing its separate window')
            plan = replace(plan, separate_preview=separate)
            if plan.plan_revision != choice.plan.plan_revision:
                raise ValueError('This pipeline changed. Review it again before applying.')
        if request.get('preview') is True:
            return plan
        if plan.luna and request.get('allow_luna') is not True:
            raise ValueError('Confirm sending text to OpenAI for Luna before applying.')
        if plan.action and request.get('allow_action') is not True:
            raise ValueError('Confirm the final action before applying.')
        for link in (home.active_input, home.active_preset):
            if os.path.lexists(link) and not link.is_symlink():
                raise ValueError(f'Cannot replace a regular file at {link.name}')
        old_name, old_method = home.preset(), home.input_method()
        previous_input = home.active_input.readlink() if home.active_input.is_symlink() else None
        previous_preset = home.active_preset.readlink() if home.active_preset.is_symlink() else None
        if cancelled and cancelled():
            raise RuntimeError('Recorder is shutting down. The selection did not change.')
        if old_name and plan.preset is None:
            files.save(home.root / '.last-pipeline', old_name)
        try:
            if not plan.action and old_method != plan.method:
                home.select_input(plan.method)
            home.select_preset(plan.preset, separate_preview=plan.separate_preview)
        except BaseException:
            # Reinstating the link can change the identity to which Luna
            # consent was bound. Never grant new consent during recovery.
            for link, target in ((home.active_preset, previous_preset), (home.active_input, previous_input)):
                if target is None:
                    link.unlink(missing_ok=True)
                elif not link.is_symlink() or link.readlink() != target:
                    files.point(link, link.parent / target)
            raise
        return plan


def command(home, choice, *, current=None, allow_luna=False, allow_action=False, preview=False,
            keep_delivery=False, separate_preview=None):
    """Pin the id and start time. A late click must never land on a newer recording."""
    return dict(command='apply-pipeline', root=str(home.root.resolve()), name=choice['preset'],
                method=choice['method'], revision=choice['revision'],
                allow_luna=allow_luna, allow_action=allow_action, preview=preview, keep_delivery=keep_delivery,
                separate_preview=choice['separate_preview'] if separate_preview is None else separate_preview,
                current={k: current[k] for k in ('id', 'started')} if current else None)


def offline(home, request):
    """Allow an offline Studio to edit defaults, never a live or queued recording."""
    home.ensure()
    with chain.scripts_in_use(home, replacing=True):
        plan = apply(home, request)
        return dict(applied='next', reason='The recorder is offline.',
                    recording_plan=None, next_pipeline=describe(plan))
