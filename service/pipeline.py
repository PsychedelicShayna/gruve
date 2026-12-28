"""From a transcript to the focused application: shape the text, then deliver it.

A failing or empty text stage falls back to the raw transcript. A terminal
action owns delivery instead; its pipeline never falls back to pasting.
"""
from dataclasses import dataclass
from time import monotonic
from pathlib import Path

from ..core.process import run
from ..deliver.input_methods import INPUT_TIMEOUT, InputMethods
from ..shape.filters import chain
from ..shape.filters.presets import Presets
from ..shape.filters.stages import Luna, Transform

STAGE_TIMEOUT = 90
ACTION_TIMEOUT = 210  # A decision can dispatch a separate 180 s code request.


@dataclass(frozen=True)
class Pipeline:
    preset: str | None
    stages: tuple[Path | Transform | Luna, ...]
    input_method: Path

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
        with chain.lock(self):
            self.select_input(name)

    def resolve(self):
        self.ensure()
        with chain.lock(self):
            plan = Pipeline(self.preset(), self.stages(), self.resolve_input())
            if plan.luna:
                self.check_luna(plan.preset, plan.luna)
            return plan


def label(stage):
    """Identify the owning folder without publishing arguments or absolute paths."""
    if isinstance(stage, Path) and stage.parent.name != 'presets':
        return f'{stage.parent.name}/{stage.name}'
    return stage.name


class Execution:
    """The still-changeable suffix of one take. Mutated only on the service loop.

    Read and advance the cursor without an await. An Apply arriving during any
    await can therefore see the precise step already claimed by this execution.
    """
    def __init__(self, plan):
        self.original = self.plan = plan
        self.begun = 0
        self.live_started = False
        self.ready = self.delivering = self.locked = False
        self.trace = []
        self.raw_fallback = False

    def start_live(self):
        self.live_started = True
        self.begun = int(self.plan.luna is not None)

    def reason(self, candidate):
        if self.delivering:
            return 'Delivery has already started.'
        if self.locked:
            return 'This listener has already processed speech.'
        if self.plan.action != candidate.action:
            return 'Changing between a command and pasted text requires a new recording.'
        if self.live_started and self.plan.luna != candidate.luna:
            return 'The live editing phase has already started.'
        for i, old in enumerate(self.plan.stages[:self.begun]):
            if i >= len(candidate.stages) or candidate.stages[i] != old:
                return f'Step {i + 1} has already started.'
        if self.ready and self.plan.stages != candidate.stages:
            return 'The text is already ready for delivery.'
        return ''

    def result(self):
        return dict(started_preset=self.original.preset, preset=self.plan.preset,
                    delivery=self.plan.stages[-1].name if self.plan.action else self.plan.input_method.name,
                    editing=self.plan.luna.mode if self.plan.luna else 'off',
                    trace=list(self.trace), raw_fallback=self.raw_fallback)

    def record(self, stage, started, outcome):
        self.trace.append(dict(name=label(stage), ms=round((monotonic() - started) * 1000), outcome=outcome))


async def deliver(pipeline, text, publish, *, before_delivery=None, send=None, edited=None, execution=None):
    """Run each claimed step once, then send with the last accepted delivery choice."""
    execution = execution or Execution(pipeline)
    warning = None
    processed = text
    # An action owns delivery. A missing decision or failed prerequisite must
    # never turn an editing command into a paste in the focused application.
    action = pipeline.action
    index = 0
    while index < len(execution.plan.stages):
        stage = execution.plan.stages[index]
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
        if stage.suffix == '.action':
            execution.delivering = True
            if before_delivery:
                await before_delivery(processed)
        await publish(pipeline=f'processing {stage.name}')
        try:
            if isinstance(stage, Transform):
                output = stage.apply(processed)
            else:
                timeout = ACTION_TIMEOUT if stage.suffix == '.action' else STAGE_TIMEOUT
                output = await run([str(stage)], processed, timeout, cwd=stage.parent)
        except Exception as exc:
            execution.record(stage, began, 'failed')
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
        break
    execution.ready = True
    if before_delivery:
        await before_delivery(processed)
    execution.delivering = True
    method = execution.plan.input_method
    await publish(pipeline='delivering')
    if send:
        await send(method, processed)
    else:
        await run([str(method)], processed, INPUT_TIMEOUT, cwd=method.parent)
    return warning
