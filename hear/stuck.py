"""When a listener that was told to stop has to be ended.

After Stop, the listener works through everything it recorded. Measured with a backlog of about
50 s on a shared core, a healthy one was silent for up to 34 s between phrases but never went half
a second without using the processor, also while loading its model. It took up to about three
times the backlog.
"""
import time

STALL = 15
LIMIT = 600


class Watch:
    """Starts counting when it is made, so make it when the listener is told to stop."""

    def __init__(self):
        self.started = self.changed = time.monotonic()
        self.seen = None

    def stuck(self, progress):
        """Why the listener has to be ended, or None. `progress` is anything that changes while it works."""
        now = time.monotonic()
        if progress != self.seen:
            self.seen, self.changed = progress, now
        if now - self.changed >= STALL:
            return f'made no progress for {STALL} s after Stop'
        if now - self.started >= LIMIT:
            return f'was still not finished {LIMIT} s after Stop'
        return None
