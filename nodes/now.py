"""Where the code of a node meets the run that it is in.

The library asks here which node is running, whether anybody still waits for it, and which folder
its files are in. Without a run, all of it is ordinary Python.
"""
from contextlib import contextmanager
from contextvars import ContextVar
from pathlib import Path

# The Task of the engine that this thread works for, or None outside of a run.
running = ContextVar("running", default=None)


class Stopped(BaseException):
    """Nobody waits for this node any more. Raised where it would begin something new."""


class Folder:
    """Where imports, prompts and notes are found. `drafts` holds text that is not saved yet, by its path."""

    def __init__(self, home, drafts=()):
        self.home = Path(home).absolute()
        self.drafts = {self.resolve(path): text for path, text in dict(drafts).items()}
        self.loaded = {}  # The text of each Python file as it was when its code was loaded.

    def resolve(self, path):
        return self.home / Path(path).expanduser()

    def read(self, path):
        """The text of a file as it is in the editor, or else on the disk."""
        path = self.resolve(path)
        return self.drafts[path] if path in self.drafts else path.read_text(encoding="utf-8")

    def shorten(self, path):
        """The path as a person would write it: from this folder, if it is in there."""
        path = Path(path)
        return path.relative_to(self.home).as_posix() if path.is_relative_to(self.home) else str(path)


folder = Folder(".")


@contextmanager
def interruptible(interrupt):
    """While this lasts, `interrupt()` is called if nobody waits for the node any more."""
    task = running.get()
    if not task:
        yield
        return
    task.check()
    task.interrupts.append(interrupt)
    try:
        yield
    finally:
        task.interrupts.remove(interrupt)


def wait_for(coroutine):
    """Run something asynchronous to its end in this thread."""
    import asyncio

    async def finish():
        loop, work = asyncio.get_running_loop(), asyncio.current_task()
        with interruptible(lambda: loop.call_soon_threadsafe(work.cancel)):
            return await coroutine

    try:
        return asyncio.run(finish())
    except asyncio.CancelledError:
        raise Stopped from None
    finally:
        coroutine.close()
