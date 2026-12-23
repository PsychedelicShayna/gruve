"""From a transcript to the focused application: shape the text, then deliver it.

A failing or empty text stage falls back to the raw transcript. A terminal
action owns delivery instead; its pipeline never falls back to pasting.
"""
from dataclasses import dataclass
from pathlib import Path

from ..core.process import run
from ..deliver.input_methods import INPUT_TIMEOUT, InputMethods
from ..shape.filters.presets import Presets
from ..shape.filters.stages import Transform

STAGE_TIMEOUT = 90
ACTION_TIMEOUT = 210  # A decision can dispatch a separate 180 s code request.


@dataclass(frozen=True)
class Pipeline:
    preset: str | None
    stages: tuple[Path | Transform, ...]
    input_method: Path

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

    def resolve(self):
        self.ensure()
        return Pipeline(self.preset(), self.stages(), self.resolve_input())

    def cycle(self, kind, step=1):
        if kind == 'input':
            names, current, select = self.input_names(), self.input_method(), self.select_input
        else:
            names, current, select = [None, *self.preset_names()], self.preset(), self.select_preset
        if not names:
            return
        index = names.index(current) if current in names else -step
        select(names[(index + step) % len(names)])


async def deliver(pipeline, text, publish):
    """Run the preset stages then the input method; returns a warning or None."""
    warning = None
    processed = text
    # An action owns delivery. A missing decision or failed prerequisite must
    # never turn an editing command into a paste in the focused application.
    action = pipeline.action
    for stage in pipeline.stages:
        await publish(pipeline=f'processing {stage.name}')
        try:
            if isinstance(stage, Transform):
                output = stage.apply(processed)
            else:
                timeout = ACTION_TIMEOUT if stage.suffix == '.action' else STAGE_TIMEOUT
                output = await run([str(stage)], processed, timeout, cwd=stage.parent)
        except Exception as exc:
            if action:
                raise
            warning = f'{stage.name} failed ({exc or type(exc).__name__}); delivered raw transcript'
        else:
            if stage.suffix == '.action':
                return None
            if output.strip():
                processed = output
                continue
            if action:
                raise RuntimeError(f'{stage.name} produced no text; action cancelled')
            warning = f'{stage.name} produced no text; delivered raw transcript'
        processed = text
        break
    await publish(pipeline='delivering')
    await run([str(pipeline.input_method)], processed, INPUT_TIMEOUT, cwd=pipeline.input_method.parent)
    return warning
