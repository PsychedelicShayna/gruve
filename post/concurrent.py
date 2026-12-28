"""Scheduling tools for ordinary Python post-processor functions."""
from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from typing import TypeVar

T = TypeVar("T")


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
