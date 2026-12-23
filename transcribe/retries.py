"""When to try a failed transcription again."""
from __future__ import annotations

from pathlib import Path
import time

from ..core.paths import DICTATION, state_home

# Providers share capped backoff and the operator's pause/resume flag.
RETRY_BASE_DELAY = 2.0
RETRY_MAX_DELAY = 60.0
RETRY_PAUSE_POLL = 5.0
RETRY_TIME_LIMIT = 15 * 60  # Time spent paused does not count.
RETRY_AFTER_MAX = 120


def retry_paused_file() -> Path:
    return state_home() / DICTATION / "retry-paused"


def retry_paused() -> bool:
    return retry_paused_file().exists()


class RetryLimit:
    """How long one request may be retried; time spent paused does not count."""

    def __init__(self):
        self.deadline = time.monotonic() + RETRY_TIME_LIMIT

    def wait_while_paused(self) -> None:
        while retry_paused():
            paused = time.monotonic()
            time.sleep(RETRY_PAUSE_POLL)
            self.deadline += time.monotonic() - paused

    def exceeded_by(self, delay: float) -> bool:
        return time.monotonic() + delay > self.deadline
