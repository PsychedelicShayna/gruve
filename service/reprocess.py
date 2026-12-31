"""One explicit run on a copy of some text. No recorder, delivery or history writes."""
from dataclasses import dataclass
from time import monotonic

from ..shape.filters import chain, inspection, library
from ..shape.filters.stages import Luna, Program, preset_stages
from .pipeline import run_stage, stage_identity


@dataclass(frozen=True)
class Plan:
    name: str
    steps: tuple
    identities: tuple
    info: tuple
    held: tuple


def inspect(home, name):
    """Resolve links and pin the actual files without touching the active selection."""
    with chain.lock(home, shared=True, timeout=.5):
        path = library.processor_path(home, name)
        stages = preset_stages(path.resolve(strict=True), root=home.presets)
        steps, held = [], []
        for stage in stages:
            if stage.suffix == '.action' or isinstance(stage, Luna) and stage.mode == 'preview':
                held.append(inspection.label(stage))
            else:
                steps.append(stage)
        ids = tuple(map(stage_identity, steps))
        info = tuple(inspection.describe(step, identity[0] if identity else None)
                     for step, identity in zip(steps, ids))
        return Plan(name, tuple(steps), ids, info, tuple(held))


async def _edit(text, step):
    # A historical take has neither a live window nor the next take's context.
    from ..shape.luna.session import Session
    editor = Session(lambda *_: None, repairs=step.repairs, visible=False)
    try:
        result = await editor.finish(text)
        if result.warning:
            raise ValueError(result.warning)
        return result.text
    finally:
        await editor.close()


async def process(home, plan, text):
    """Stop at the first failure. A raw fallback would look like a successful test."""
    if not plan.steps or not text:
        raise ValueError("Choose a post-processor with a text step and some input.")
    started = monotonic()
    with chain.scripts_in_use(home):
        if inspect(home, plan.name) != plan:
            raise ValueError("The post-processor changed. Reload it before running.")
        for step, expected in zip(plan.steps, plan.identities):
            if isinstance(step, Program):
                from ..post.worker import execute, output
                value = output(await execute(step, text))
                return value, monotonic() - started
            if step.suffix == '.action':
                raise ValueError("History cannot run a delivery command.")
            if isinstance(step, Luna):
                text = await _edit(text, step)
            else:
                text = await run_stage(step, text, expected)
            if not text.strip():
                raise ValueError(f"{inspection.label(step)} returned no text.")
    return text, monotonic() - started
