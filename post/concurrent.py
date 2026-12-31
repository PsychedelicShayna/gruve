"""Scheduling tools for ordinary Python post-processor functions."""
from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from contextlib import asynccontextmanager
from contextvars import ContextVar, copy_context
from typing import TypeVar

T = TypeVar("T")


_jobs = ContextVar("post_jobs", default=None)


def defer(work):
    """Start a coroutine without blocking ordered delivery. Call from async process().

    The worker still supervises this job. A Studio test or History replay waits
    for it. Results are ignored. Use a normal wire to share a return value.
    """
    jobs = _jobs.get()
    if not asyncio.iscoroutine(work):
        raise TypeError("Pass a coroutine, for example defer(review(said)).")
    if jobs is None or len(jobs) >= 64:
        work.close()
        if jobs is None:
            raise RuntimeError("Call defer from a post-processor function.")
        raise ValueError("At most 64 deferred calls per recording.")

    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        work.close()
        raise RuntimeError("Use async def process to defer a coroutine.") from None
    context = copy_context()
    context.run(_jobs.set, None)
    jobs.append(loop.create_task(work, context=context))


@asynccontextmanager
async def deferred_work():
    jobs = []
    token = _jobs.set(jobs)
    try:
        yield jobs
        if jobs:
            await asyncio.gather(*jobs, return_exceptions=True)
    except BaseException:
        for task in jobs:
            task.cancel()
        if jobs:
            await asyncio.gather(*jobs, return_exceptions=True)
        raise
    finally:
        _jobs.reset(token)
    failures = [exc for task in jobs if not task.cancelled() and (exc := task.exception())]
    if failures:
        raise BaseExceptionGroup("A deferred call failed", failures)


def present(result):
    """A missing answer and whitespace-only text are never default winners."""
    return bool(result.strip()) if isinstance(result, str) else result is not None


async def race(*attempts: Awaitable[T], accept: Callable[[T], bool] = present,
               timeout: float | None = None) -> T:
    """Return the first acceptable result. Cancel and drain the other attempts.

    Pass fresh coroutines, including asyncio.sleep(delay, result=fallback) for
    a timed fallback. To keep a losing call alive, give it another consumer and
    pass asyncio.shield(task). Exceptions in your acceptance test propagate.
    """
    if not attempts:
        raise ValueError("Give race at least one attempt.")
    failures = []
    running = []
    try:
        async with asyncio.timeout(timeout):
            for attempt in attempts:
                running.append(asyncio.ensure_future(attempt))
            for future in asyncio.as_completed(running):
                try:
                    result = await future
                except Exception as exc:
                    failures.append(exc)
                else:
                    if accept(result):
                        return result
        if failures:
            raise ExceptionGroup("No successful attempt", failures)
        raise ValueError("No result passed the acceptance test.")
    finally:
        for task in running:
            task.cancel()
        await asyncio.gather(*running, return_exceptions=True)


def fastest(*senders: Callable[[object], Awaitable[T]], accept: Callable[[T], bool] = present,
            timeout: float | None = None) -> Callable[[object], Awaitable[T]]:
    """Make one step out of several: give each sender the same conversation and race them.

        luna = partial(endpoints.OPENAI_RESPONSES.send, model="gpt-6-luna")
        haiku = partial(endpoints.ANTHROPIC_MESSAGES.send, model="claude-haiku-5-5")
        reply = await fastest(luna, haiku, timeout=5)(chat)

    A sender is anything that takes one argument and can be awaited, such as an endpoint's
    `send` with its keywords already given (`functools.partial`). The result is the same as
    `await race(luna(chat), haiku(chat), timeout=5)`. `accept=` and `timeout=` are race's.
    """
    if not senders or not all(callable(sender) for sender in senders):
        raise ValueError("Give fastest at least one sender, such as partial(endpoints.OPENAI_RESPONSES.send, model=\"gpt-6-luna\").")

    async def step(conversation):
        return await race(*(sender(conversation) for sender in senders), accept=accept, timeout=timeout)
    return step
