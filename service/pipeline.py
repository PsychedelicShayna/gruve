"""From a transcript to the focused application: shape the text, then deliver it.

A failing or empty text stage falls back to the raw transcript. A terminal
action owns delivery instead; its pipeline never falls back to pasting.
"""
from dataclasses import dataclass, field
from functools import lru_cache
import hashlib
import stat
from time import monotonic
from pathlib import Path

from ..core.files import executable
from ..core.process import run
from ..deliver.input_methods import BUILTIN_INPUTS, INPUT_TIMEOUT, InputMethods
from ..shape.filters import chain, inspection, source_files
from ..shape.filters.inspection import label
from ..shape.filters.presets import Presets
from ..shape.filters.stages import Luna, Program, Transform

STAGE_TIMEOUT = 90
# An application may ask for the clipboard a moment after the keys. The next paste must not replace it before that.
PASTE_PAUSE = .15
ACTION_TIMEOUT = 210  # A decision can dispatch a separate 180 s code request.


def stamp(path):
    try:
        info = path.lstat()
        identity = source_files.identity(info)
        if stat.S_ISLNK(info.st_mode):
            return identity, source_files.identity(path.stat())
        return identity
    except FileNotFoundError:
        return None


@lru_cache(maxsize=256)
def _shared_prompts(stage, ident):
    # Keep only literal dependency paths in the cache. Never load a program to inspect it.
    if not ident or stage.suffix != '.py' or not isinstance(ident[0], int) or ident[3] > 16 * 1024:
        return ()
    from ..post.files import references
    try:
        text = source_files.read(stage, expected=ident)
        return tuple(stage.parent / r.path for r in references(text) if r.kind == 'prompt' and '\0' not in r.path)
    except (OSError, ValueError, RecursionError):
        return ()


def stage_identity(stage):
    if not isinstance(stage, Path):
        return None
    # A standalone adapter can use either instructions(__file__) or its
    # own same-stem file. Track both, including for legacy aliases.
    prompt = stage.with_name('system-prompt.md')
    alternate = stage.with_suffix('.md')
    ident = stamp(stage)
    return (ident, stamp(prompt), stamp(alternate) if alternate != prompt else None,
            tuple(map(stamp, _shared_prompts(stage, ident))))


@dataclass(frozen=True)
class Pipeline:
    preset: str | None
    stages: tuple[Path | Transform | Luna, ...]
    input_method: Path
    method: str | None = None
    separate_preview: bool = False
    identities: tuple = field(init=False)
    step_info: tuple = field(init=False, compare=False, repr=False)
    plan_revision: str = field(init=False, compare=False, repr=False)
    delivery_identity: tuple | None = field(init=False)

    def __post_init__(self):
        ids = tuple(map(stage_identity, self.stages))
        object.__setattr__(self, 'identities', ids)
        object.__setattr__(self, 'step_info', tuple(inspection.describe(s, info[0] if info else None)
                                                   for s, info in zip(self.stages, ids)))
        object.__setattr__(self, 'delivery_identity', stamp(self.input_method))
        version = repr((self.preset, self.stages, ids, self.method, self.input_method, self.delivery_identity))
        object.__setattr__(self, 'plan_revision', hashlib.sha256(version.encode()).hexdigest())

    @property
    def delivery_name(self):
        return self.stages[-1].name if self.action else self.method or self.input_method.name

    @property
    def luna(self):
        return self.stages[0] if self.stages and isinstance(self.stages[0], Luna) else None

    @property
    def action(self):
        """An action owns delivery; its text must never be pasted instead."""
        return bool(self.stages and self.stages[-1].suffix == '.action')


class Home(Presets, InputMethods):
    """The settings folder: the filters and input methods in it, and which are active."""

    def __init__(self, root):
        Presets.__init__(self, root)
        InputMethods.__init__(self, root)

    def ensure(self):
        self.ensure_presets()
        self.ensure_inputs()

    def activate_input(self, name):
        with chain.lock(self, follow_root=True):
            self.select_input(name)

    def resolve(self):
        self.ensure()
        with chain.lock(self, timeout=.5, follow_root=True, shared=True):
            name, stages = self.preset(), self.stages()
            separate_preview = False
            if stages and isinstance(stages[0], Luna):
                separate_preview = self.check_luna(name, stages[0])
            return Pipeline(name, stages, self.resolve_input(), self.input_method(), separate_preview)


class ScriptChanged(RuntimeError):
    """A selected program or its instructions were replaced during a recording."""


async def run_stage(stage, text, expected):
    """Run a single saved step with the same file checks for dictation and History."""
    if isinstance(stage, Transform):
        return stage.apply(text)
    if stage_identity(stage) != expected:
        raise ScriptChanged('The script or prompt changed after selection')
    timeout = ACTION_TIMEOUT if stage.suffix == '.action' else STAGE_TIMEOUT
    return await run([str(stage)], text, timeout, cwd=stage.parent, private=True)


def named_method(config, name):
    """The input method that a Paste node names. It is in the same folder as the ones for dictation."""
    methods = InputMethods(config)
    path = methods.inputs / name
    if Path(name).name != name or name.startswith('.'):
        raise RuntimeError(f'{name!r} is not the name of an input method. Nothing was pasted.')
    if name in BUILTIN_INPUTS and not path.exists() and methods.inputs.is_dir():
        methods.restore(name)
    if not executable(path):
        raise RuntimeError(f'There is no input method named {name} in {methods.inputs}. Nothing was pasted.')
    return path.resolve()


class Execution:
    """The still-changeable suffix of one take. Mutated only on the service loop.

    Read and advance the cursor without an await. An Apply arriving during any
    await can therefore see the precise step already claimed by this execution.
    """
    def __init__(self, plan):
        self.original = self.plan = plan
        self.begun = 0
        self.claimed = {}
        self.live_started = False
        self.ready = self.delivering = self.locked = False
        self.trace = []
        self.raw_fallback = False
        self.retained = None
        self.remaining = 0  # Pastes that follow the one being sent.

    def start_live(self):
        self.live_started = True
        self.begun = int(self.plan.luna is not None)

    def reason(self, candidate):
        if self.delivering:
            return 'Delivery has already started.'
        if self.retained is not None:
            return 'This post-processor finished without a paste.'
        if self.locked:
            return 'This listener has already processed speech.'
        if self.plan.action != candidate.action:
            return 'Changing between a command and pasted text requires a new recording.'
        if self.live_started and (self.plan.luna != candidate.luna
                                  or self.plan.separate_preview != candidate.separate_preview):
            return 'The live editing phase has already started.'
        for i, old in enumerate(self.plan.stages[:self.begun]):
            if i >= len(candidate.stages) or candidate.stages[i] != old:
                return f'Step {i + 1} has already started.'
            if i in self.claimed and self.claimed[i] != candidate.identities[i]:
                return f'Step {i + 1} already started with different files.'
        if self.ready and self.plan.stages != candidate.stages:
            return 'The text is already ready for delivery.'
        return ''

    def result(self):
        return dict(started_preset=self.original.preset, preset=self.plan.preset,
                    delivery=None if self.retained is not None else self.plan.delivery_name,
                    editing=self.plan.luna.mode if self.plan.luna else 'off',
                    plan_revision=self.plan.plan_revision, step_info=self.plan.step_info,
                    trace=list(self.trace), raw_fallback=self.raw_fallback)

    def record(self, stage, started, outcome):
        item = dict(name=label(stage), ms=round((monotonic() - started) * 1000), outcome=outcome)
        if outcome == 'empty':
            item['reason'] = 'No text returned'
        elif outcome == 'failed':
            item['reason'] = 'Editing did not finish' if isinstance(stage, Luna) else 'Step failed'
        self.trace.append(item)


async def deliver(pipeline, text, publish, *, before_delivery=None, send=None, edited=None, execution=None, supervise=None):
    """Run each claimed step once, then send with the last accepted delivery choice.

    A graph can paste several times. `before_delivery` and `send` are called for each one, in order.
    """
    execution = execution or Execution(pipeline)
    warning = None
    processed = text
    pastes, config = None, None
    # An action owns delivery. A missing decision or failed prerequisite must
    # never turn an editing command into a paste in the focused application.
    action = pipeline.action
    index = 0
    while index < len(execution.plan.stages):
        stage = execution.plan.stages[index]
        if stage.suffix == '.action':
            # Queue and focus waits are still before the command. A different
            # approved command (or a new preceding step) may win during them.
            if before_delivery:
                await before_delivery(processed)
            stage = execution.plan.stages[index]
            if stage.suffix != '.action':
                continue
            execution.delivering = True
        expected = execution.plan.identities[index]
        execution.claimed[index] = expected
        index += 1
        execution.begun = index
        began = monotonic()
        if isinstance(stage, Luna):
            if index != 1 or action:
                raise ValueError('Invalid Luna pipeline')
            if edited is None:
                warning = 'Luna unavailable in this recording mode. Kept the original transcript'
            else:
                warning = edited.warning
                if stage.mode == 'apply' and edited.text.strip():
                    processed = edited.text
            if not execution.trace:
                execution.record(stage, began, 'skipped' if edited is None else 'ok')
            continue
        await publish(pipeline=f'processing {stage.name}')
        if isinstance(stage, Program):
            from ..post.worker import execute, output
            try:
                reply = await execute(stage, processed, supervise=supervise)
            except Exception:
                # A graph owns its effects. An error must never turn its input into a paste.
                execution.record(stage, began, 'failed')
                execution.retained = ("Processing failed", text)
                execution.ready = True
                return "Post-processor failed. No paste was requested from GRUVE."
            execution.record(stage, began, 'ok')
            processed = output(reply)
            pastes, config = [item for item in reply["pastes"] if item["text"]], stage.root.parent
            if not pastes:
                execution.retained = ("Processed" if processed is not None else "No text output", processed or "")
                execution.ready = True
                return None
            continue
        try:
            output = await run_stage(stage, processed, expected)
        except Exception as exc:
            execution.record(stage, began, 'failed')
            if isinstance(exc, ScriptChanged):
                execution.trace[-1]['reason'] = str(exc)
            if action:
                raise
            warning = f'{stage.name} failed ({exc or type(exc).__name__}); delivered raw transcript'
        else:
            if stage.suffix == '.action':
                execution.record(stage, began, 'ok')
                return None
            if output.strip():
                execution.record(stage, began, 'ok')
                processed = output
                continue
            execution.record(stage, began, 'empty')
            if action:
                raise RuntimeError(f'{stage.name} produced no text; action cancelled')
            warning = f'{stage.name} produced no text; delivered raw transcript'
        processed = text
        execution.raw_fallback = True
        for rest in execution.plan.stages[index:]:
            execution.trace.append(dict(name=label(rest), ms=0, outcome='skipped', reason='Using original words'))
        break
    execution.ready = True
    if pastes is None:
        pastes = [dict(text=processed, method='')]
    named = {}
    for index, item in enumerate(pastes):
        if index:
            import asyncio  # Not above: every key press loads this module, and only this needs it.
            await asyncio.sleep(PASTE_PAUSE)
        if before_delivery:
            await before_delivery(processed)  # All of the text, so that a failure at any paste keeps all of it.
        execution.delivering = True
        if not index:  # A missing method stops the take before the first paste, not halfway.
            named = {name: named_method(config, name) for name in {item['method'] for item in pastes} if name}
        method = named.get(item['method'], execution.plan.input_method)
        await publish(pipeline='delivering')
        # The same for one that was changed: the first paste looks at what every later one needs.
        chosen = not all(later['method'] for later in (item, *(() if index else pastes)))
        if chosen and stamp(execution.plan.input_method) != execution.plan.delivery_identity:
            raise RuntimeError('The delivery method changed after selection. Recover the unsent result.')
        execution.remaining = len(pastes) - index - 1
        if send:
            await send(method, item['text'])
        else:
            await run([str(method)], item['text'], INPUT_TIMEOUT, cwd=method.parent, private=True)
    return warning
